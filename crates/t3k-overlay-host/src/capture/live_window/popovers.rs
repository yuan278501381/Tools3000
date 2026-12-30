//! 截图 9 分支强互斥弹出层总控 (`popovers.rs`) — 1:1 对齐 `main` (`e3fb5d09`)。
//!
//! 架构职责（子模块清晰解耦，严控单文件行数）：
//! - `popover_types.rs`：共享枚举、精确锚点定位引擎与 `PopupClickOutcome`；
//! - `popover_style.rs`：8 类专属 `StylePopover`；
//! - `popover_dropdown.rs`：20+ 类 `DropdownType`（含级联二级子菜单与悬停实时预览）、4 类 `SubmenuKind` 与 7 类 `SliderPopupType`；
//! - `popover_customizer.rs`：2 列「更多工具」快捷面板与 3 列分组卡片自定义面板；
//! - 本文件：3×4 `AspectRatioPopup`（含顶栏右侧互换横竖）、`SizeMenuPopup`（含原地精确尺寸编辑入口）、
//!   多码逐行卡片 `QrResultPopup`（每条独立复制 + 安全 URL 打开 + 复制后按规则关闭）、以及统一绘制/点击/悬停/拖拽总入口。

use std::cell::Cell;
use std::ffi::c_void;
use std::sync::{Mutex, OnceLock};

use t3k_capture_grab::AspectRatioPreset;
use t3k_capture_grab::selection::{
    ASPECT_RATIO_POPUP_DISPLAY_ORDER, aspect_ratio_short_label_localized,
    compute_selection_rect_for_aspect_ratio, swap_aspect_ratio_preset,
};
use t3k_capture_markup::{ActiveCapturePopup, MarkupColor, PopupRect};
use t3k_graphics::{
    ColorF, FloatingOverlayStyle, GlassBackdropContext, GlassPanelStyle, HudAvoidanceEngine,
    MonitorWorkArea, PointF, RectF, RectI, SurfaceMaterial, ThemePalette, VectorIconId,
    draw_glass_panel,
};
use t3k_screen_selector::ScreenRect;
use t3k_system::RuntimeCapabilitiesSnapshot;
use windows::Win32::Foundation::{COLORREF, HWND, LPARAM, LRESULT, POINT, RECT, WPARAM};
use windows::Win32::Graphics::Direct2D::ID2D1RenderTarget;
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::System::LibraryLoader::{GetProcAddress, LoadLibraryW};
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{GetFocus, SetFocus, VK_ESCAPE};
use windows::Win32::UI::Shell::ShellExecuteW;
use windows::Win32::UI::WindowsAndMessaging::{
    BringWindowToTop, CallNextHookEx, EndDialog, GA_ROOT, GetAncestor, GetSystemMetrics,
    GetWindowRect, HHOOK, HWND_TOPMOST, IsChild, IsWindow, MSG, MSGF_DIALOGBOX, PM_NOREMOVE,
    PM_REMOVE, PeekMessageW, PostMessageW, SM_CXSCREEN, SM_CYSCREEN, SW_SHOWNORMAL, SWP_NOMOVE,
    SWP_NOSIZE, SWP_SHOWWINDOW, SetForegroundWindow, SetWindowPos, SetWindowsHookExW,
    UnhookWindowsHookEx, WH_MSGFILTER, WM_CHAR, WM_COMMAND, WM_INITDIALOG, WM_KEYDOWN,
    WM_KEYFIRST, WM_KEYLAST, WM_KEYUP, WM_NCDESTROY, WM_SHOWWINDOW, WM_SYSKEYDOWN, WM_SYSKEYUP,
};
use windows::core::{PCWSTR, s, w};

use crate::capture::capture_overlay::CaptureOverlayMultiMonitor;
use crate::capture::live_window::hud_renderer::copy_text_to_clipboard;
use crate::capture::live_window::live_preview::ModalSystemDialogGuard;
use crate::capture::live_window::popover_customizer::{
    apply_customizer_action, draw_toolbar_customizer_content_d2d, layout_toolbar_customizer,
};
use crate::capture::live_window::popover_dropdown::{
    apply_beauty_padding_slider_at_x, apply_dropdown_or_slider_action, apply_slider_popup_at_x,
    draw_dropdown_or_submenu_d2d, draw_slider_popup_content_d2d, handle_dropdown_hover_update,
    layout_dropdown_menu, layout_slider_popup, layout_submenu_popup,
};
use crate::capture::live_window::popover_style::{
    apply_style_popover_action, apply_style_slider_at_x, draw_style_popover_content_d2d,
    layout_style_popover,
};
pub use crate::capture::live_window::popover_types::{
    DROPDOWN_FONT_FAMILIES, DROPDOWN_FONT_VISIBLE_ROWS, POPOVER_COLOR_PALETTE, PopoverHitAction,
    PopoverHitItem, PopupClickOutcome, SliderDragTarget,
};
use crate::capture::live_window::popover_types::{
    icon_slot_for_optical_size, resolve_anchored_popup_rect,
};
use crate::capture::live_window::popover_widgets::{
    draw_aspect_ratio_preview_d2d, draw_capsule_switch_d2d, draw_popover_divider_themed_d2d,
    draw_segmented_active_card_themed_d2d, draw_segmented_track_themed_d2d,
};
use crate::native_win::{
    TextDrawOptions, color_to_d2d, draw_themed_text_with_options_d2d, now_epoch_ms, rect_f_to_d2d,
    render_vector_icon_d2d, to_wide_null,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rounded_rect};

/// 判断字符串是否为允许安全外部打开的 `http://` 或 `https://` URL。
#[inline]
pub fn is_safe_http_url(raw: &str) -> bool {
    let trimmed = raw.trim();
    trimmed.starts_with("https://") || trimmed.starts_with("http://")
}

/// 二维码单条复制/打开操作收口策略（SSOT，1:1 对照 `main:CaptureInputMouse.cpp`）：
/// 按住 `Ctrl` 保持弹窗连续操作，未按 `Ctrl` 则关闭弹窗并退出截屏覆盖层。
#[inline]
pub(crate) fn finish_qr_action_outcome(
    ov: &mut CaptureOverlayMultiMonitor,
    ctrl_held: bool,
) -> PopupClickOutcome {
    if ctrl_held {
        PopupClickOutcome::Consumed
    } else {
        ov.close_all_popups(false);
        PopupClickOutcome::CloseOverlayAfterCopy
    }
}

/// 将 `QrResultPopupState::decoded_text` 按行拆分为多码条目列表（兼容单码与 `\n` 分隔多码）。
pub fn parse_qr_entries(decoded: &str) -> Vec<String> {
    let list: Vec<String> = decoded
        .lines()
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect();
    if list.is_empty() && !decoded.trim().is_empty() {
        vec![decoded.trim().to_string()]
    } else {
        list
    }
}

/// 布局总入口：返回 `(主弹窗矩形, 命中列表)`（兼容 `cursor_policy.rs` 调用签名）。
pub fn layout_active_popup(
    ov: &CaptureOverlayMultiMonitor,
    anchor: RectF,
    mon: MonitorWorkArea,
) -> (PopupRect, Vec<PopoverHitItem>) {
    let (main_pr, _child, hits) = layout_active_popup_full(ov, anchor, mon);
    (main_pr, hits)
}

/// 布局完整入口：同时返回可选级联子菜单矩形。
pub fn layout_active_popup_full(
    ov: &CaptureOverlayMultiMonitor,
    anchor: RectF,
    mon: MonitorWorkArea,
) -> (PopupRect, Option<PopupRect>, Vec<PopoverHitItem>) {
    let eff_anchor = if ov.popup_anchor_rect.is_valid() {
        ov.popup_anchor_rect
    } else {
        anchor
    };
    match &ov.active_popup {
        ActiveCapturePopup::None => (PopupRect::default(), None, Vec::new()),
        ActiveCapturePopup::ToolbarCustomizer(st) => {
            let (pr, hits) = layout_toolbar_customizer(ov, st, eff_anchor, mon);
            (pr, None, hits)
        }
        ActiveCapturePopup::StylePopover(st) => {
            let (pr, hits) = layout_style_popover(ov, st.kind, eff_anchor, mon);
            (pr, None, hits)
        }
        ActiveCapturePopup::DropdownMenu(st) => {
            layout_dropdown_menu(ov, st.kind, ov.dropdown_active_parent_idx, eff_anchor, mon)
        }
        ActiveCapturePopup::SliderPopup(st) => {
            let (pr, hits) = layout_slider_popup(ov, st.kind, eff_anchor, mon);
            (pr, None, hits)
        }
        ActiveCapturePopup::SubmenuPopup(st) => {
            let (pr, hits) = layout_submenu_popup(ov, st.kind, eff_anchor, mon);
            (pr, None, hits)
        }
        ActiveCapturePopup::SizeMenuPopup(_) => {
            let (pr, hits) = layout_size_menu_popup(ov, eff_anchor, mon);
            (pr, None, hits)
        }
        ActiveCapturePopup::AspectRatioPopup(_) => {
            let (pr, hits) = layout_aspect_ratio_popup(ov, eff_anchor, mon);
            (pr, None, hits)
        }
        ActiveCapturePopup::QrResultPopup(st) => {
            let (pr, hits) = layout_qr_result_popup(ov, &st.decoded_text, eff_anchor, mon);
            (pr, None, hits)
        }
    }
}

/// 6) `SizeMenuPopup` 1:1 布局（px/dp 分段 + 换算公式 + 坐标/单位 Switch + 5 预设 + 自定义尺寸行内输入）。
fn layout_size_menu_popup(
    ov: &CaptureOverlayMultiMonitor,
    anchor: RectF,
    mon: MonitorWorkArea,
) -> (PopupRect, Vec<PopoverHitItem>) {
    let scale = mon.dpi_scale.clamp(0.85, 5.0);
    let i18n = OverlayI18n::global();
    let w = 248.0 * scale;
    let h = 266.0 * scale;
    let margin = 6.0 * scale;
    let gap = 8.0 * scale;
    let x = anchor
        .left
        .clamp(mon.bounds.left + margin, (mon.bounds.right - w - margin).max(mon.bounds.left + margin));
    let up_y = anchor.top - h - gap;
    let y = if up_y >= mon.bounds.top + margin {
        up_y
    } else {
        (anchor.bottom + gap).min((mon.bounds.bottom - h - margin).max(mon.bounds.top + margin))
    };
    let pr: PopupRect = HudAvoidanceEngine::clamp_to_bounds(
        RectF::from_xywh(x, y, w, h),
        mon.bounds,
        margin,
    )
    .into();

    let mut hits = Vec::new();
    let pad = 14.0 * scale;
    let inner_w = w - pad * 2.0;

    // 1. px | dp 分段切换
    let seg_y = pr.top + 12.0 * scale;
    let seg_h = 28.0 * scale;
    let half = inner_w * 0.5;
    hits.push(PopoverHitItem::simple(
        RectF::from_xywh(pr.left + pad, seg_y, half, seg_h),
        PopoverHitAction::SizeToggleUnit(false),
        "px",
        !ov.size_unit_dp,
    ));
    hits.push(PopoverHitItem::simple(
        RectF::from_xywh(pr.left + pad + half, seg_y, half, seg_h),
        PopoverHitAction::SizeToggleUnit(true),
        "dp",
        ov.size_unit_dp,
    ));

    // 2. 显示坐标 / 显示单位开关行
    let row_y1 = pr.top + 74.0 * scale;
    let row_h = 30.0 * scale;
    hits.push(PopoverHitItem::simple(
        RectF::from_xywh(pr.left + 8.0 * scale, row_y1, w - 16.0 * scale, row_h),
        PopoverHitAction::SizeToggleShowPos,
        i18n.tr("显示选区坐标", "Show Position (x, y)"),
        ov.show_pos_in_hud,
    ));
    let row_y2 = row_y1 + row_h + 2.0 * scale;
    hits.push(PopoverHitItem::simple(
        RectF::from_xywh(pr.left + 8.0 * scale, row_y2, w - 16.0 * scale, row_h),
        PopoverHitAction::SizeToggleShowUnit,
        i18n.tr("显示单位标签", "Show Unit Label"),
        ov.show_unit_in_hud,
    ));

    // 3. 5 档固定尺寸预设（第 1 行 2 枚 + 第 2 行 3 枚，1:1 对齐 main:computeSizeMenuLayoutFromRect）
    let chip_gap = 5.0 * scale;
    let chip_h = 24.0 * scale;
    let r1_y = row_y2 + row_h + 28.0 * scale;
    let r1_w = (inner_w - chip_gap) * 0.5;
    for (i, (pw, ph)) in [(1920, 1080), (1280, 720)].into_iter().enumerate() {
        hits.push(PopoverHitItem::simple(
            RectF::from_xywh(pr.left + pad + (i as f32) * (r1_w + chip_gap), r1_y, r1_w, chip_h),
            PopoverHitAction::SizeApplyPreset(pw, ph),
            format!("{pw}×{ph}"),
            false,
        ));
    }
    let r2_y = r1_y + chip_h + chip_gap;
    let r2_w = (inner_w - chip_gap * 2.0) / 3.0;
    for (i, (pw, ph)) in [(1080, 1080), (800, 600), (640, 480)].into_iter().enumerate() {
        hits.push(PopoverHitItem::simple(
            RectF::from_xywh(pr.left + pad + (i as f32) * (r2_w + chip_gap), r2_y, r2_w, chip_h),
            PopoverHitAction::SizeApplyPreset(pw, ph),
            format!("{pw}×{ph}"),
            false,
        ));
    }

    // 4. 底部「自定义精确尺寸 (W × H)」进入原地行内编辑
    let custom_y = r2_y + chip_h + 8.0 * scale;
    hits.push(PopoverHitItem::simple(
        RectF::from_xywh(pr.left + 8.0 * scale, custom_y, w - 16.0 * scale, 28.0 * scale),
        PopoverHitAction::SizeEnterInlineEdit,
        i18n.tr("自定义精确尺寸 (W × H)...", "Custom Exact Size (W x H)..."),
        false,
    ));

    (pr, hits)
}

/// 7) `AspectRatioPopup` 1:1 复刻 `main` 3 列 4 行布局 + 顶栏右侧「互换横竖」按钮。
fn layout_aspect_ratio_popup(
    ov: &CaptureOverlayMultiMonitor,
    anchor: RectF,
    mon: MonitorWorkArea,
) -> (PopupRect, Vec<PopoverHitItem>) {
    let scale = mon.dpi_scale.clamp(0.85, 5.0);
    let i18n = OverlayI18n::global();
    let free_label = i18n.tr("自由", "Free");
    let pad = 12.0 * scale;
    let gap = 6.0 * scale;
    let cell_w = 72.0 * scale;
    let cell_h = 30.0 * scale;
    let header_h = 34.0 * scale;
    let w = pad * 2.0 + 3.0 * cell_w + 2.0 * gap;
    let h = header_h + pad + 4.0 * cell_h + 3.0 * gap + pad * 0.6;

    let pr = resolve_anchored_popup_rect(
        anchor,
        ov.scene.primary_toolbar_rect,
        ov.scene.secondary_toolbar_rect,
        mon,
        w,
        h,
        scale,
    );
    let mut hits = Vec::new();

    // 顶栏右侧「互换」按钮
    hits.push(PopoverHitItem::simple(
        RectF::from_xywh(pr.right - pad - 60.0 * scale, pr.top + 8.0 * scale, 60.0 * scale, 22.0 * scale),
        PopoverHitAction::AspectSwap,
        i18n.tr("互换", "Swap"),
        false,
    ));

    // 第 0 行：Free 占 2 列 + 1:1 占 1 列；第 1~3 行各 3 列（共 11 项，1:1 匹配 ASPECT_RATIO_POPUP_DISPLAY_ORDER）
    let grid_top = pr.top + header_h + 4.0 * scale;
    for (idx, preset) in ASPECT_RATIO_POPUP_DISPLAY_ORDER.iter().enumerate() {
        let rc = if idx == 0 {
            RectF::from_xywh(pr.left + pad, grid_top, cell_w * 2.0 + gap, cell_h)
        } else if idx == 1 {
            RectF::from_xywh(pr.left + pad + (cell_w + gap) * 2.0, grid_top, cell_w, cell_h)
        } else {
            let rem = idx - 2;
            let r = 1 + rem / 3;
            let c = rem % 3;
            RectF::from_xywh(
                pr.left + pad + (c as f32) * (cell_w + gap),
                grid_top + (r as f32) * (cell_h + gap),
                cell_w,
                cell_h,
            )
        };
        hits.push(PopoverHitItem::simple(
            rc,
            PopoverHitAction::AspectPick(*preset),
            aspect_ratio_short_label_localized(*preset, &free_label),
            ov.aspect_ratio == *preset,
        ));
    }

    (pr, hits)
}

/// 8) `QrResultPopup` 1:1 升级为多码逐行卡片（每条独立复制 + 安全 URL 打开 + 复制后按规则关闭）。
fn layout_qr_result_popup(
    ov: &CaptureOverlayMultiMonitor,
    decoded_text: &str,
    anchor: RectF,
    mon: MonitorWorkArea,
) -> (PopupRect, Vec<PopoverHitItem>) {
    let scale = mon.dpi_scale.clamp(0.85, 5.0);
    let i18n = OverlayI18n::global();
    let entries = parse_qr_entries(decoded_text);
    let row_count = entries.len().clamp(1, 6);
    let pad = 12.0 * scale;
    let w = 340.0 * scale;
    let row_h = 44.0 * scale;
    let row_gap = 6.0 * scale;
    let header_h = 34.0 * scale;
    let footer_h = 26.0 * scale;
    let h = header_h
        + pad
        + (row_count as f32) * row_h
        + (row_count.saturating_sub(1) as f32) * row_gap
        + footer_h;

    let pr = resolve_anchored_popup_rect(
        anchor,
        ov.scene.primary_toolbar_rect,
        ov.scene.secondary_toolbar_rect,
        mon,
        w,
        h,
        scale,
    );
    let mut hits = Vec::new();
    hits.push(PopoverHitItem::simple(
        RectF::from_xywh(pr.right - pad - 22.0 * scale, pr.top + 7.0 * scale, 22.0 * scale, 22.0 * scale),
        PopoverHitAction::QrClose,
        "x",
        false,
    ));

    let list_top = pr.top + header_h + 4.0 * scale;
    let btn_w = 54.0 * scale;
    let btn_h = 26.0 * scale;
    for (idx, text) in entries.iter().take(6).enumerate() {
        let ry = list_top + (idx as f32) * (row_h + row_gap);
        let copy_x = pr.right - pad - btn_w;
        hits.push(PopoverHitItem::simple(
            RectF::from_xywh(copy_x, ry + (row_h - btn_h) * 0.5, btn_w, btn_h),
            PopoverHitAction::QrCopyText(text.clone()),
            i18n.tr("复制", "Copy"),
            false,
        ));
        if is_safe_http_url(text) {
            let open_x = copy_x - btn_w - 6.0 * scale;
            hits.push(PopoverHitItem::simple(
                RectF::from_xywh(open_x, ry + (row_h - btn_h) * 0.5, btn_w, btn_h),
                PopoverHitAction::QrOpenUrl(text.clone()),
                i18n.tr("打开", "Open"),
                false,
            ));
        }
    }
    (pr, hits)
}

/// 统一 D2D 绘制当前唯一活跃弹出层（签名与 `visual_snapshot.rs` 100% 保持兼容）。
#[allow(clippy::too_many_arguments)]
pub fn draw_active_popup_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    origin_offset: (f32, f32),
    ov: &CaptureOverlayMultiMonitor,
    anchor: RectF,
    mon: MonitorWorkArea,
    cursor_screen: (i32, i32),
    palette: &ThemePalette,
    floating_style: FloatingOverlayStyle,
    material: SurfaceMaterial,
    backdrop: Option<&GlassBackdropContext>,
    caps: &RuntimeCapabilitiesSnapshot,
) -> RectF {
    let (main_pr, child_pr, hits) = layout_active_popup_full(ov, anchor, mon);
    if !main_pr.is_valid() {
        return RectF::default();
    }
    let scale = mon.dpi_scale.clamp(0.85, 5.0);
    let cursor_pt = PointF::new(cursor_screen.0 as f32, cursor_screen.1 as f32);
    let gp_style = GlassPanelStyle {
        is_dark: palette.is_dark,
        shadow_scale: scale,
        fast_interactive_mode: caps.is_software_adapter,
        overlay_style: floating_style,
        material,
    };
    let to_local = |r: RectF| -> RectF {
        RectF::new(
            r.left + origin_offset.0,
            r.top + origin_offset.1,
            r.right + origin_offset.0,
            r.bottom + origin_offset.1,
        )
    };
    let panel_local = to_local(main_pr.into());
    // 1:1 `main:CaptureToolbarCustomizer.cpp:453`：自定义工具栏大面板采用 14*s 柔润外圆角，其余轻弹层保持 11.5*s
    let panel_radius = if matches!(ov.active_popup, ActiveCapturePopup::ToolbarCustomizer(_)) {
        14.0 * scale
    } else {
        11.5 * scale
    };
    draw_glass_panel(
        rt,
        panel_local,
        panel_radius,
        &gp_style,
        palette,
        backdrop,
        caps.transparency_enabled,
    );

    match &ov.active_popup {
        ActiveCapturePopup::ToolbarCustomizer(_) => {
            draw_toolbar_customizer_content_d2d(
                gfx, rt, origin_offset, ov.customizer_more_mode, panel_local, &hits, cursor_pt, scale, palette,
            );
        }
        ActiveCapturePopup::StylePopover(st) => {
            draw_style_popover_content_d2d(
                gfx, rt, origin_offset, ov, st.kind, panel_local, &hits, cursor_pt, scale, palette,
            );
        }
        ActiveCapturePopup::DropdownMenu(_) | ActiveCapturePopup::SubmenuPopup(_) => {
            draw_dropdown_or_submenu_d2d(
                gfx,
                rt,
                origin_offset,
                ov,
                child_pr,
                &hits,
                cursor_pt,
                scale,
                palette,
                &gp_style,
                backdrop,
                caps,
            );
        }
        ActiveCapturePopup::SliderPopup(st) => {
            draw_slider_popup_content_d2d(
                gfx, rt, origin_offset, ov, st.kind, panel_local, &hits, cursor_pt, scale, palette,
            );
        }
        ActiveCapturePopup::SizeMenuPopup(_) => {
            draw_size_menu_content_d2d(
                gfx, rt, origin_offset, ov, panel_local, &hits, cursor_pt, scale, palette,
            );
        }
        ActiveCapturePopup::AspectRatioPopup(_) => {
            draw_aspect_ratio_content_d2d(
                gfx, rt, origin_offset, panel_local, &hits, cursor_pt, scale, palette,
            );
        }
        ActiveCapturePopup::QrResultPopup(st) => {
            draw_qr_result_content_d2d(
                gfx, rt, origin_offset, &st.decoded_text, panel_local, &hits, cursor_pt, scale, palette,
            );
        }
        ActiveCapturePopup::None => {}
    }

    main_pr.into()
}

#[allow(clippy::too_many_arguments)]
fn draw_size_menu_content_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    origin_offset: (f32, f32),
    ov: &CaptureOverlayMultiMonitor,
    panel_local: RectF,
    hits: &[PopoverHitItem],
    cursor_pt: PointF,
    scale: f32,
    palette: &ThemePalette,
) {
    let i18n = OverlayI18n::global();
    let pad = 14.0 * scale;
    let to_local = |r: RectF| -> RectF {
        RectF::new(
            r.left + origin_offset.0,
            r.top + origin_offset.1,
            r.right + origin_offset.0,
            r.bottom + origin_offset.1,
        )
    };
    draw_segmented_track_themed_d2d(
        rt,
        RectF::from_xywh(panel_local.left + pad, panel_local.top + 12.0 * scale, panel_local.width() - pad * 2.0, 28.0 * scale),
        7.0 * scale,
        scale,
        palette,
    );
    let formula = format!("1 dp = {:.2} px ({}%)", scale, (scale * 100.0).round() as i32);
    let sub_font_px = (11.8 * scale).max(11.8);
    let body_font_px = (12.0 * scale).max(11.8);
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &formula,
        RectF::from_xywh(panel_local.left + pad, panel_local.top + 44.0 * scale, panel_local.width() - pad * 2.0, 18.0 * scale),
        palette.muted_text,
        sub_font_px,
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Center,
        &TextDrawOptions {
            respect_text_scale: false,
            wrap: false,
            ..Default::default()
        },
    );
    draw_popover_divider_themed_d2d(rt, panel_local.left + pad, panel_local.right - pad, panel_local.top + 67.0 * scale, scale, palette);
    draw_popover_divider_themed_d2d(rt, panel_local.left + pad, panel_local.right - pad, panel_local.top + 141.0 * scale, scale, palette);
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &i18n.tr("常用固定尺寸", "Common Fixed Sizes"),
        RectF::from_xywh(panel_local.left + pad, panel_local.top + 145.0 * scale, panel_local.width() - pad * 2.0, 18.0 * scale),
        palette.muted_text,
        sub_font_px,
        TextWeight::SemiBold,
        TextAlign::Leading,
        TextParaAlign::Center,
        &TextDrawOptions {
            respect_text_scale: false,
            wrap: false,
            ..Default::default()
        },
    );

    for h in hits {
        let local_rc = to_local(h.rect);
        let hovered = h.rect.contains_point(cursor_pt);
        match h.action {
            PopoverHitAction::SizeToggleUnit(_) => {
                let inner = local_rc.inset(2.0 * scale, 2.0 * scale);
                if h.is_selected {
                    draw_segmented_active_card_themed_d2d(rt, inner, 5.5 * scale, scale, palette);
                }
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &h.label,
                    inner,
                    if h.is_selected { palette.accent_text } else { palette.secondary_text },
                    body_font_px,
                    if h.is_selected { TextWeight::SemiBold } else { TextWeight::Medium },
                    TextAlign::Center,
                    TextParaAlign::Center,
                    &TextDrawOptions { respect_text_scale: false, wrap: false, ..Default::default() },
                );
            }
            PopoverHitAction::SizeToggleShowPos | PopoverHitAction::SizeToggleShowUnit => {
                if hovered
                    && let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.hover_bg), None) }
                {
                    unsafe {
                        rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(local_rc), 6.0 * scale), &br);
                    }
                }
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &h.label,
                    RectF::new(local_rc.left + 8.0 * scale, local_rc.top, local_rc.right - 44.0 * scale, local_rc.bottom),
                    palette.primary_text,
                    body_font_px,
                    TextWeight::Medium,
                    TextAlign::Leading,
                    TextParaAlign::Center,
                    &TextDrawOptions { respect_text_scale: false, wrap: false, ..Default::default() },
                );
                let sw_rc = RectF::from_xywh(
                    local_rc.right - 38.0 * scale,
                    local_rc.top + (local_rc.height() - 18.0 * scale) * 0.5,
                    32.0 * scale,
                    18.0 * scale,
                );
                draw_capsule_switch_d2d(rt, sw_rc, h.is_selected, hovered, scale, palette);
            }
            PopoverHitAction::SizeApplyPreset(_, _) => {
                let bg = if hovered {
                    palette.accent_soft_bg
                } else if palette.is_high_contrast {
                    palette.chip_bg
                } else if palette.is_dark {
                    ColorF::rgba(1.0, 1.0, 1.0, 0.06)
                } else {
                    ColorF::rgba(0.06, 0.09, 0.16, 0.045)
                };
                let chip_rr = rounded_rect(rect_f_to_d2d(local_rc), 6.0 * scale);
                if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bg), None) } {
                    unsafe {
                        rt.FillRoundedRectangle(&chip_rr, &br);
                    }
                }
                let rim_col = if hovered {
                    Some(palette.accent_border)
                } else if palette.is_high_contrast {
                    Some(palette.chip_border)
                } else {
                    None
                };
                if let Some(rc) = rim_col
                    && let Ok(rb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(rc), None) }
                {
                    unsafe {
                        rt.DrawRoundedRectangle(&chip_rr, &rb, (1.0 * scale).max(1.0), None);
                    }
                }
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &h.label,
                    local_rc,
                    if hovered { palette.accent_text } else { palette.primary_text },
                    sub_font_px,
                    TextWeight::Medium,
                    TextAlign::Center,
                    TextParaAlign::Center,
                    &TextDrawOptions { respect_text_scale: false, wrap: false, ..Default::default() },
                );
            }
            PopoverHitAction::SizeEnterInlineEdit => {
                if hovered
                    && let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.hover_bg), None) }
                {
                    unsafe {
                        rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(local_rc), 6.0 * scale), &br);
                    }
                }
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &h.label,
                    local_rc,
                    palette.accent_text,
                    body_font_px,
                    TextWeight::SemiBold,
                    TextAlign::Center,
                    TextParaAlign::Center,
                    &TextDrawOptions { respect_text_scale: false, wrap: false, ..Default::default() },
                );
            }
            _ => {}
        }
    }
    let _ = ov;
}

#[allow(clippy::too_many_arguments)]
fn draw_aspect_ratio_content_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    origin_offset: (f32, f32),
    panel_local: RectF,
    hits: &[PopoverHitItem],
    cursor_pt: PointF,
    scale: f32,
    palette: &ThemePalette,
) {
    let i18n = OverlayI18n::global();
    let pad = 12.0 * scale;
    let to_local = |r: RectF| -> RectF {
        RectF::new(
            r.left + origin_offset.0,
            r.top + origin_offset.1,
            r.right + origin_offset.0,
            r.bottom + origin_offset.1,
        )
    };
    let title_font_px = (12.2 * scale).max(11.8);
    let item_font_px = (11.8 * scale).max(11.8);
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &i18n.tr("选区比例", "Aspect Ratio"),
        RectF::new(
            panel_local.left + pad,
            panel_local.top + 7.0 * scale,
            panel_local.right - 76.0 * scale,
            panel_local.top + 30.0 * scale,
        ),
        palette.primary_text,
        title_font_px,
        TextWeight::SemiBold,
        TextAlign::Leading,
        TextParaAlign::Center,
        &TextDrawOptions { respect_text_scale: false, wrap: false, ..Default::default() },
    );
    draw_popover_divider_themed_d2d(rt, panel_local.left + pad, panel_local.right - pad, panel_local.top + 33.0 * scale, scale, palette);

    for h in hits {
        let local_rc = to_local(h.rect);
        let hovered = h.rect.contains_point(cursor_pt);
        match h.action {
            PopoverHitAction::AspectSwap => {
                let bg = if hovered {
                    palette.accent_soft_bg
                } else if palette.is_dark {
                    ColorF::rgba(1.0, 1.0, 1.0, 0.08)
                } else {
                    ColorF::rgba(0.06, 0.09, 0.16, 0.055)
                };
                if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bg), None) } {
                    unsafe {
                        rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(local_rc), 5.5 * scale), &br);
                    }
                }
                let slot = icon_slot_for_optical_size(
                    PointF::new(local_rc.left + 11.0 * scale, (local_rc.top + local_rc.bottom) * 0.5),
                    12.0 * scale,
                );
                render_vector_icon_d2d(gfx, rt, VectorIconId::ActionSwap, slot, palette.accent_text, None);
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &h.label,
                    RectF::new(local_rc.left + 19.0 * scale, local_rc.top, local_rc.right - 4.0 * scale, local_rc.bottom),
                    palette.accent_text,
                    item_font_px,
                    TextWeight::SemiBold,
                    TextAlign::Center,
                    TextParaAlign::Center,
                    &TextDrawOptions { respect_text_scale: false, wrap: false, ..Default::default() },
                );
            }
            PopoverHitAction::AspectPick(preset) => {
                let bg = if h.is_selected {
                    if palette.is_high_contrast {
                        palette.accent_soft_bg
                    } else {
                        palette.accent.with_alpha(if palette.is_dark { 0.26 } else { 0.16 })
                    }
                } else if hovered {
                    palette.hover_bg
                } else if palette.is_high_contrast {
                    palette.chip_bg
                } else if palette.is_dark {
                    ColorF::rgba(1.0, 1.0, 1.0, 0.045)
                } else {
                    ColorF::rgba(0.06, 0.09, 0.16, 0.035)
                };
                let rr = rounded_rect(rect_f_to_d2d(local_rc), 6.5 * scale);
                if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bg), None) } {
                    unsafe {
                        rt.FillRoundedRectangle(&rr, &br);
                    }
                }
                // 选中态补齐高辨识强调描边 + 右上微晶指示点（浅/深/毛玻璃/高对比度一眼分辨）
                let rim = if h.is_selected {
                    Some((
                        if palette.is_high_contrast {
                            palette.accent_border
                        } else {
                            palette.accent.with_alpha(if palette.is_dark { 0.80 } else { 0.68 })
                        },
                        if palette.is_high_contrast { 1.8 } else { 1.4 },
                    ))
                } else if palette.is_high_contrast {
                    Some((palette.chip_border, 1.0))
                } else {
                    None
                };
                if let Some((rc, w)) = rim
                    && let Ok(rb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(rc), None) }
                {
                    unsafe {
                        rt.DrawRoundedRectangle(&rr, &rb, (w * scale).max(1.2), None);
                    }
                }
                if h.is_selected
                    && let Ok(dot_br) = unsafe {
                        rt.CreateSolidColorBrush(
                            &color_to_d2d(if palette.is_high_contrast { palette.accent_text } else { palette.accent }),
                            None,
                        )
                    }
                {
                    let dr = (2.1 * scale).max(1.8);
                    unsafe {
                        rt.FillEllipse(
                            &t3k_graphics::d2d_ellipse(
                                PointF::new(local_rc.right - 5.2 * scale, local_rc.top + 5.2 * scale),
                                dr,
                                dr,
                            ),
                            &dot_br,
                        );
                    }
                }
                let fg = if h.is_selected { palette.accent_text } else { palette.primary_text };
                let p_rc = RectF::from_xywh(
                    local_rc.left + 6.0 * scale,
                    local_rc.top + 7.0 * scale,
                    14.0 * scale,
                    16.0 * scale,
                );
                draw_aspect_ratio_preview_d2d(rt, p_rc, preset, scale, fg);
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &h.label,
                    RectF::new(local_rc.left + 22.0 * scale, local_rc.top, local_rc.right - 4.0 * scale, local_rc.bottom),
                    fg,
                    item_font_px,
                    if h.is_selected { TextWeight::SemiBold } else { TextWeight::Medium },
                    TextAlign::Center,
                    TextParaAlign::Center,
                    &TextDrawOptions { respect_text_scale: false, wrap: false, ..Default::default() },
                );
            }
            _ => {}
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_qr_result_content_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    origin_offset: (f32, f32),
    decoded_text: &str,
    panel_local: RectF,
    hits: &[PopoverHitItem],
    cursor_pt: PointF,
    scale: f32,
    palette: &ThemePalette,
) {
    let i18n = OverlayI18n::global();
    let pad = 12.0 * scale;
    let entries = parse_qr_entries(decoded_text);
    let to_local = |r: RectF| -> RectF {
        RectF::new(
            r.left + origin_offset.0,
            r.top + origin_offset.1,
            r.right + origin_offset.0,
            r.bottom + origin_offset.1,
        )
    };
    let header_title = format!(
        "{} ({})",
        i18n.tr("二维码识别结果", "QR Code Result"),
        entries.len()
    );
    let title_font_px = (12.5 * scale).max(11.8);
    let body_font_px = (12.0 * scale).max(11.8);
    let foot_font_px = (11.8 * scale).max(11.8);
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &header_title,
        RectF::new(panel_local.left + pad, panel_local.top + 6.0 * scale, panel_local.right - 40.0 * scale, panel_local.top + 30.0 * scale),
        palette.primary_text,
        title_font_px,
        TextWeight::SemiBold,
        TextAlign::Leading,
        TextParaAlign::Center,
        &TextDrawOptions { respect_text_scale: false, wrap: false, ..Default::default() },
    );
    draw_popover_divider_themed_d2d(rt, panel_local.left + pad, panel_local.right - pad, panel_local.top + 33.0 * scale, scale, palette);

    let list_top = panel_local.top + 38.0 * scale;
    let row_h = 44.0 * scale;
    let row_gap = 6.0 * scale;
    for (idx, text) in entries.iter().take(6).enumerate() {
        let ry = list_top + (idx as f32) * (row_h + row_gap);
        let card_rc = RectF::from_xywh(panel_local.left + pad, ry, panel_local.width() - pad * 2.0, row_h);
        let card_bg = if palette.is_dark {
            ColorF::rgba(1.0, 1.0, 1.0, 0.05)
        } else {
            ColorF::rgba(0.06, 0.09, 0.16, 0.035)
        };
        if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(card_bg), None) } {
            unsafe {
                rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(card_rc), 7.0 * scale), &br);
            }
        }
        let btn_reserve = if is_safe_http_url(text) { 124.0 * scale } else { 64.0 * scale };
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            text,
            RectF::new(card_rc.left + 8.0 * scale, card_rc.top + 2.0 * scale, card_rc.right - btn_reserve, card_rc.bottom - 2.0 * scale),
            palette.primary_text,
            body_font_px,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            &TextDrawOptions { respect_text_scale: false, wrap: false, ellipsis: true, ..Default::default() },
        );
    }

    for h in hits {
        let local_rc = to_local(h.rect);
        let hovered = h.rect.contains_point(cursor_pt);
        match h.action {
            PopoverHitAction::QrClose => {
                if hovered
                    && let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(palette.hover_bg), None) }
                {
                    unsafe {
                        rt.FillRoundedRectangle(&rounded_rect(rect_f_to_d2d(local_rc), 5.0 * scale), &br);
                    }
                }
                let slot = icon_slot_for_optical_size(
                    PointF::new((local_rc.left + local_rc.right) * 0.5, (local_rc.top + local_rc.bottom) * 0.5),
                    13.0 * scale,
                );
                render_vector_icon_d2d(gfx, rt, VectorIconId::ActionClose, slot, palette.secondary_text, None);
            }
            PopoverHitAction::QrCopyText(_) | PopoverHitAction::QrOpenUrl(_) => {
                let is_copy = matches!(h.action, PopoverHitAction::QrCopyText(_));
                // 修复浅色模式「打开」按钮 white@0.08 叠白底隐形缺陷：统一收口至 `palette.chip_bg` + `palette.chip_border`
                let bg = if is_copy {
                    if hovered { palette.accent } else { palette.accent_soft_bg }
                } else if hovered {
                    palette.chip_hover_bg
                } else {
                    palette.chip_bg
                };
                let rr = rounded_rect(rect_f_to_d2d(local_rc), 5.5 * scale);
                if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bg), None) } {
                    unsafe {
                        rt.FillRoundedRectangle(&rr, &br);
                    }
                }
                let rim = if is_copy {
                    if palette.is_high_contrast || !hovered {
                        Some(palette.accent_border)
                    } else {
                        None
                    }
                } else if hovered {
                    Some(palette.chip_hover_border)
                } else {
                    Some(palette.chip_border)
                };
                if let Some(rc) = rim
                    && let Ok(rb) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(rc), None) }
                {
                    unsafe {
                        rt.DrawRoundedRectangle(
                            &rr,
                            &rb,
                            if palette.is_high_contrast { (1.25 * scale).max(1.25) } else { 0.9 * scale },
                            None,
                        );
                    }
                }
                let fg = if is_copy && hovered {
                    palette.on_accent
                } else if is_copy {
                    palette.accent_text
                } else {
                    palette.chip_text
                };
                draw_themed_text_with_options_d2d(
                    gfx,
                    rt,
                    &h.label,
                    local_rc,
                    fg,
                    body_font_px,
                    TextWeight::SemiBold,
                    TextAlign::Center,
                    TextParaAlign::Center,
                    &TextDrawOptions { respect_text_scale: false, wrap: false, ..Default::default() },
                );
            }
            _ => {}
        }
    }

    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &i18n.tr("点击复制并退出 · 按住 Ctrl 复制保留窗口", "Click Copy to finish · Hold Ctrl to keep open"),
        RectF::new(panel_local.left + pad, panel_local.bottom - 22.0 * scale, panel_local.right - pad, panel_local.bottom - 3.0 * scale),
        palette.muted_text,
        foot_font_px,
        TextWeight::Medium,
        TextAlign::Leading,
        TextParaAlign::Center,
        &TextDrawOptions { respect_text_scale: false, wrap: false, ellipsis: true, ..Default::default() },
    );
}

/// 兼容旧测试签名（返回 `true` 表示点击被弹窗消费，不再继续路由）。
pub fn handle_active_popup_click(
    ov: &mut CaptureOverlayMultiMonitor,
    pt: (i32, i32),
    anchor: RectF,
    mon: MonitorWorkArea,
) -> bool {
    !matches!(
        handle_active_popup_click_ex(ov, pt, anchor, mon, false),
        PopupClickOutcome::NotOpen | PopupClickOutcome::DismissedAndPassthrough
    )
}

/// 完整弹窗点击分发（1:1 修复 `@verifier` #18 第 2 条）：
/// - 点中弹窗内部或级联子菜单 -> 执行对应动作；
/// - 点中弹窗外部且落在「同一触发按钮 (`popup_anchor_rect`)」 -> 收起并返回 `Consumed`（防止立刻闪开）；
/// - 点中弹窗外部且不在同一触发按钮 -> 收起并返回 `DismissedAndPassthrough`，允许下方另一工具按钮 1 次点击直接生效！
pub fn handle_active_popup_click_ex(
    ov: &mut CaptureOverlayMultiMonitor,
    pt: (i32, i32),
    anchor: RectF,
    mon: MonitorWorkArea,
    ctrl_held: bool,
) -> PopupClickOutcome {
    if !ov.active_popup.is_open() {
        return PopupClickOutcome::NotOpen;
    }
    let p = PointF::new(pt.0 as f32, pt.1 as f32);
    let (main_pr, child_pr, hits) = layout_active_popup_full(ov, anchor, mon);

    let in_panel = main_pr.contains(p.x, p.y) || child_pr.is_some_and(|c| c.contains(p.x, p.y));
    if !in_panel {
        let same_trigger = ov.popup_anchor_rect.is_valid() && ov.popup_anchor_rect.contains_point(p);
        // [3.9] 悬停自动弹开后 450ms 保护期内反手点击同一触发按钮：将其锁定为点击常驻态，绝不闪关！
        if same_trigger && ov.hover_menu.try_lock_on_same_trigger_click(now_epoch_ms()) {
            return PopupClickOutcome::Consumed;
        }
        ov.close_all_popups(true);
        return if same_trigger {
            PopupClickOutcome::Consumed
        } else {
            PopupClickOutcome::DismissedAndPassthrough
        };
    }

    let Some(hit) = hits.iter().rev().find(|h| h.rect.contains_point(p)) else {
        return PopupClickOutcome::Consumed;
    };

    match &hit.action {
        PopoverHitAction::CustomizerPreset(_)
        | PopoverHitAction::CustomizerToggleTool(_)
        | PopoverHitAction::CustomizerInvokeMoreTool(_)
        | PopoverHitAction::CustomizerEnterFullMode
        | PopoverHitAction::CustomizerEditShortcuts
        | PopoverHitAction::CustomizerReset
        | PopoverHitAction::CustomizerClose => apply_customizer_action(ov, &hit.action),

        PopoverHitAction::StyleToggleEnable(_)
        | PopoverHitAction::StylePickAutoColor(_)
        | PopoverHitAction::StylePickColor(_, _)
        | PopoverHitAction::StylePickCustomColor(_)
        | PopoverHitAction::StylePickLineStyle(_, _)
        | PopoverHitAction::StylePickWidth(_, _)
        | PopoverHitAction::StylePickOpacity(_, _)
        | PopoverHitAction::StylePickRadius(_, _)
        | PopoverHitAction::StyleToggleCurvedDots
        | PopoverHitAction::StylePickEffectMode(_)
        | PopoverHitAction::StyleSliderTrack { .. } => {
            apply_style_popover_action(ov, &hit.action, hit.rect, p.x)
        }

        PopoverHitAction::SizeToggleUnit(dp) => {
            ov.size_unit_dp = *dp;
            if let ActiveCapturePopup::SizeMenuPopup(ref mut st) = ov.active_popup {
                st.unit_dp = *dp;
                ov.toolbar.active_popup = ov.active_popup.clone();
            }
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::SizeToggleShowPos => {
            ov.show_pos_in_hud = !ov.show_pos_in_hud;
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::SizeToggleShowUnit => {
            ov.show_unit_in_hud = !ov.show_unit_in_hud;
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::SizeApplyPreset(pw, ph) => {
            apply_fixed_selection_size(ov, *pw, *ph);
            ov.close_all_popups(false);
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::SizeEnterInlineEdit => {
            if let Some(sel) = ov.selector.selection {
                ov.close_all_popups(false);
                ov.size_inline_edit.begin(sel.width, sel.height, now_epoch_ms());
            }
            PopupClickOutcome::Consumed
        }

        PopoverHitAction::AspectPick(preset) => {
            ov.aspect_ratio = *preset;
            if *preset != AspectRatioPreset::Free
                && let Some(sel) = ov.selector.selection
            {
                let cur = RectI::new(sel.x, sel.y, sel.x + sel.width, sel.y + sel.height);
                let next = compute_selection_rect_for_aspect_ratio(
                    cur,
                    *preset,
                    ov.virtual_bounds,
                    8.0,
                );
                let _ = ov.selector.set_selection_clamped(
                    ScreenRect::new(next.left, next.top, next.width(), next.height()),
                    8,
                );
                ov.locked_toolbar_anchor = None;
            }
            ov.close_all_popups(false);
            PopupClickOutcome::Consumed
        }
        PopoverHitAction::AspectSwap => {
            let next_preset = swap_aspect_ratio_preset(ov.aspect_ratio);
            ov.aspect_ratio = next_preset;
            if let Some(sel) = ov.selector.selection {
                let (nw, nh) = (sel.height.max(8), sel.width.max(8));
                let cx = sel.x + sel.width / 2;
                let cy = sel.y + sel.height / 2;
                let nx = (cx - nw / 2).clamp(
                    ov.virtual_bounds.left,
                    (ov.virtual_bounds.right - nw).max(ov.virtual_bounds.left),
                );
                let ny = (cy - nh / 2).clamp(
                    ov.virtual_bounds.top,
                    (ov.virtual_bounds.bottom - nh).max(ov.virtual_bounds.top),
                );
                let _ = ov
                    .selector
                    .set_selection_clamped(ScreenRect::new(nx, ny, nw, nh), 8);
                ov.locked_toolbar_anchor = None;
            }
            PopupClickOutcome::Consumed
        }

        PopoverHitAction::QrCopyText(text) => {
            let _ = copy_text_to_clipboard(text);
            let i18n = OverlayI18n::global();
            ov.loupe_toast_text = i18n.tr("已复制二维码内容", "QR content copied");
            ov.loupe_toast_until_ms = now_epoch_ms() + 1400;
            finish_qr_action_outcome(ov, ctrl_held)
        }
        PopoverHitAction::QrOpenUrl(url) => {
            if is_safe_http_url(url) {
                let verb = to_wide_null("open");
                let target = to_wide_null(url.trim());
                unsafe {
                    let _ = ShellExecuteW(
                        None,
                        PCWSTR(verb.as_ptr()),
                        PCWSTR(target.as_ptr()),
                        PCWSTR::null(),
                        PCWSTR::null(),
                        SW_SHOWNORMAL,
                    );
                }
            }
            finish_qr_action_outcome(ov, ctrl_held)
        }
        PopoverHitAction::QrClose => {
            ov.close_all_popups(false);
            PopupClickOutcome::Consumed
        }

        _ => apply_dropdown_or_slider_action(ov, &hit.action, hit.rect, p.x),
    }
}

/// 连续拖拽滑块更新（在 `WM_MOUSEMOVE` 期间调用）。
pub fn handle_active_popup_slider_drag(
    ov: &mut CaptureOverlayMultiMonitor,
    target: SliderDragTarget,
    cursor_x: f32,
) {
    match target {
        SliderDragTarget::SliderPopup {
            kind,
            track_rect,
            min,
            max,
        } => apply_slider_popup_at_x(ov, kind, track_rect, min, max, cursor_x),
        SliderDragTarget::StylePopover {
            kind,
            track_rect,
            min,
            max,
        } => apply_style_slider_at_x(ov, kind, track_rect, min, max, cursor_x),
        SliderDragTarget::BeautyPaddingDropdown {
            track_rect,
            min,
            max,
        } => apply_beauty_padding_slider_at_x(ov, track_rect, min, max, cursor_x),
    }
}

/// 弹窗悬停更新（驱动级联子菜单自动展开与美化外壳悬停实时预览）。
pub fn handle_active_popup_hover(
    ov: &mut CaptureOverlayMultiMonitor,
    pt: (i32, i32),
    anchor: RectF,
    mon: MonitorWorkArea,
) -> bool {
    if !matches!(ov.active_popup, ActiveCapturePopup::DropdownMenu(_)) {
        return false;
    }
    let (_, _, hits) = layout_active_popup_full(ov, anchor, mon);
    handle_dropdown_hover_update(ov, &hits, PointF::new(pt.0 as f32, pt.1 as f32))
}

/// 将精确固定宽高应用到当前选区（居中锚定并安全钳制至虚拟屏幕内）。
pub fn apply_fixed_selection_size(ov: &mut CaptureOverlayMultiMonitor, pw: i32, ph: i32) {
    let w = pw.clamp(8, ov.virtual_bounds.width().max(8));
    let h = ph.clamp(8, ov.virtual_bounds.height().max(8));
    let (cx, cy) = ov
        .selector
        .selection
        .map(|s| (s.x + s.width / 2, s.y + s.height / 2))
        .unwrap_or((
            ov.virtual_bounds.left + ov.virtual_bounds.width() / 2,
            ov.virtual_bounds.top + ov.virtual_bounds.height() / 2,
        ));
    let nx = (cx - w / 2).clamp(
        ov.virtual_bounds.left,
        (ov.virtual_bounds.right - w).max(ov.virtual_bounds.left),
    );
    let ny = (cy - h / 2).clamp(
        ov.virtual_bounds.top,
        (ov.virtual_bounds.bottom - h).max(ov.virtual_bounds.top),
    );
    let _ = ov
        .selector
        .set_selection_clamped(ScreenRect::new(nx, ny, w, h), 8);
    ov.scene.drag_start = (nx, ny);
    ov.scene.drag_end = (nx + w, ny + h);
    ov.locked_toolbar_anchor = None;
}

// ============================================================================
// 原生系统拾色器增强版（[3.10] 1:1 复刻 `main:CaptureColorDialog.cpp`）
// ============================================================================

/// 增强系统拾色器请求参数（含定位锚点与工具栏上下边界，防对话框被 TOPMOST 截图层遮挡）。
#[derive(Debug, Clone, Copy)]
pub struct CaptureColorDialogRequest {
    pub owner_hwnd: HWND,
    pub initial_color: MarkupColor,
    pub anchor_center_screen: (i32, i32),
    pub toolbar_top_screen: i32,
    pub toolbar_bottom_screen: i32,
}

/// 增强系统拾色器返回结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct CaptureColorDialogResult {
    pub accepted: bool,
    pub chosen_color: Option<MarkupColor>,
    pub dismissed_by_escape: bool,
}

#[repr(C)]
struct ChooseColorWExAbi {
    l_struct_size: u32,
    hwnd_owner: *mut c_void,
    h_instance: *mut c_void,
    rgb_result: u32,
    lp_cust_colors: *mut u32,
    flags: u32,
    l_cust_data: isize,
    lpfn_hook: *const c_void,
    lp_template_name: *const u16,
}

const CC_RGBINIT_EX: u32 = 0x0000_0001;
const CC_FULLOPEN_EX: u32 = 0x0000_0002;
const CC_ENABLEHOOK_EX: u32 = 0x0000_0010;
const CC_ANYCOLOR_EX: u32 = 0x0000_0100;
const IDCANCEL_CMD: usize = 2;

struct ActiveColorDialogSession {
    request: CaptureColorDialogRequest,
    dialog_hwnd: HWND,
    msg_filter_hook: HHOOK,
    dismissed_by_escape: bool,
    positioned: bool,
    activated: bool,
}

thread_local! {
    static ACTIVE_COLOR_DIALOG_SESSION: Cell<*mut ActiveColorDialogSession> = const { Cell::new(std::ptr::null_mut()) };
}

fn color_dialog_custom_slots() -> &'static Mutex<[COLORREF; 16]> {
    static SLOTS: OnceLock<Mutex<[COLORREF; 16]>> = OnceLock::new();
    SLOTS.get_or_init(|| {
        Mutex::new([
            COLORREF(0x0044_44EF),
            COLORREF(0x0016_73F9),
            COLORREF(0x0008_B3EA),
            COLORREF(0x005E_C522),
            COLORREF(0x00F6_823B),
            COLORREF(0x00F6_5C8B),
            COLORREF(0x0099_48EC),
            COLORREF(0x00A6_B814),
            COLORREF(0x002A_170F),
            COLORREF(0x0055_4133),
            COLORREF(0x008B_7464),
            COLORREF(0x00FF_FFFF),
            COLORREF(0x00ED_3A7C),
            COLORREF(0x0048_1DE1),
            COLORREF(0x00C7_8402),
            COLORREF(0x0081_B910),
        ])
    })
}

/// 纯几何：1:1 对齐 `main:CaptureColorDialog.cpp::positionAndActivateColorDialog`，
/// 优先紧贴工具栏下方 10px 弹出，下方空间不足时翻转至工具栏上方 10px，严守工作区 10px 边距。
pub fn compute_color_dialog_position(
    dlg_size: (i32, i32),
    anchor_center: (i32, i32),
    toolbar_top: i32,
    toolbar_bottom: i32,
    work_area: RectI,
) -> (i32, i32) {
    let margin = 10;
    let dlg_w = dlg_size.0.max(1);
    let dlg_h = dlg_size.1.max(1);
    let min_x = work_area.left + margin;
    let max_x = (work_area.right - dlg_w - margin).max(min_x);
    let x = (anchor_center.0 - dlg_w / 2).clamp(min_x, max_x);

    let min_y = work_area.top + margin;
    let max_y = (work_area.bottom - dlg_h - margin).max(min_y);
    let mut y = toolbar_bottom + margin;
    if y + dlg_h > work_area.bottom - margin {
        y = toolbar_top - dlg_h - margin;
    }
    y = y.clamp(min_y, max_y);
    (x, y)
}

unsafe fn position_and_activate_color_dialog(
    hdlg: HWND,
    req: Option<&CaptureColorDialogRequest>,
    force_focus: bool,
) {
    if hdlg.0.is_null() || !unsafe { IsWindow(Some(hdlg)).as_bool() } {
        return;
    }
    let mut target_xy: Option<(i32, i32)> = None;
    if let Some(r) = req {
        let mut dlg_rc = RECT::default();
        if unsafe { GetWindowRect(hdlg, &mut dlg_rc).is_ok() } {
            let dlg_w = (dlg_rc.right - dlg_rc.left).max(1);
            let dlg_h = (dlg_rc.bottom - dlg_rc.top).max(1);
            let hmon = unsafe {
                MonitorFromPoint(
                    POINT {
                        x: r.anchor_center_screen.0,
                        y: r.anchor_center_screen.1,
                    },
                    MONITOR_DEFAULTTONEAREST,
                )
            };
            let mut mi = MONITORINFO {
                cbSize: std::mem::size_of::<MONITORINFO>() as u32,
                ..Default::default()
            };
            let work = if !hmon.is_invalid() && unsafe { GetMonitorInfoW(hmon, &mut mi).as_bool() }
            {
                RectI::new(mi.rcWork.left, mi.rcWork.top, mi.rcWork.right, mi.rcWork.bottom)
            } else {
                let sw = unsafe { GetSystemMetrics(SM_CXSCREEN) }.max(800);
                let sh = unsafe { GetSystemMetrics(SM_CYSCREEN) }.max(600);
                RectI::new(0, 0, sw, sh)
            };
            target_xy = Some(compute_color_dialog_position(
                (dlg_w, dlg_h),
                r.anchor_center_screen,
                r.toolbar_top_screen,
                r.toolbar_bottom_screen,
                work,
            ));
        }
    }

    unsafe {
        if let Some((tx, ty)) = target_xy {
            // 严禁携带 SWP_NOZORDER / SWP_NOACTIVATE，确保对话框真正浮于 TOPMOST 截图层上方并获焦
            let _ = SetWindowPos(
                hdlg,
                Some(HWND_TOPMOST),
                tx,
                ty,
                0,
                0,
                SWP_NOSIZE | SWP_SHOWWINDOW,
            );
        } else {
            let _ = SetWindowPos(
                hdlg,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
        }
        if force_focus {
            let _ = BringWindowToTop(hdlg);
            let _ = SetForegroundWindow(hdlg);
            let cur_focus = GetFocus();
            if cur_focus.0.is_null() || (cur_focus != hdlg && !IsChild(hdlg, cur_focus).as_bool()) {
                let _ = SetFocus(Some(hdlg));
            }
        }
    }
}

unsafe extern "system" fn color_dialog_msg_filter_proc(
    code: i32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    let sess_ptr = ACTIVE_COLOR_DIALOG_SESSION.with(Cell::get);
    let next_hook = if !sess_ptr.is_null() {
        unsafe { (*sess_ptr).msg_filter_hook }
    } else {
        HHOOK::default()
    };
    if code == MSGF_DIALOGBOX as i32 && !sess_ptr.is_null() && lparam.0 != 0 {
        let msg = unsafe { &*(lparam.0 as *const MSG) };
        if (msg.message == WM_KEYDOWN || msg.message == WM_SYSKEYDOWN)
            && msg.wParam.0 == VK_ESCAPE.0 as usize
        {
            let sess = unsafe { &mut *sess_ptr };
            let mut dlg = sess.dialog_hwnd;
            if dlg.0.is_null() || !unsafe { IsWindow(Some(dlg)).as_bool() } {
                dlg = unsafe { GetAncestor(msg.hwnd, GA_ROOT) };
            }
            if !dlg.0.is_null() && unsafe { IsWindow(Some(dlg)).as_bool() } {
                sess.dismissed_by_escape = true;
                // 统一派发 IDCANCEL 命令，绕过 comdlg32 子控件偶发吞 Esc 暗坑
                let _ = unsafe { PostMessageW(Some(dlg), WM_COMMAND, WPARAM(IDCANCEL_CMD), LPARAM(0)) };
                return LRESULT(1);
            }
        }
    }
    unsafe { CallNextHookEx(Some(next_hook), code, wparam, lparam) }
}

unsafe extern "system" fn capture_color_dialog_hook_proc(
    hdlg: HWND,
    ui_msg: u32,
    wparam: WPARAM,
    _lparam: LPARAM,
) -> usize {
    let sess_ptr = ACTIVE_COLOR_DIALOG_SESSION.with(Cell::get);
    if ui_msg == WM_INITDIALOG {
        if !sess_ptr.is_null() {
            let sess = unsafe { &mut *sess_ptr };
            sess.dialog_hwnd = hdlg;
            let req = sess.request;
            unsafe { position_and_activate_color_dialog(hdlg, Some(&req), true) };
            sess.positioned = true;
        }
        return 0;
    }
    if ui_msg == WM_SHOWWINDOW && wparam.0 != 0 && !sess_ptr.is_null() {
        let sess = unsafe { &mut *sess_ptr };
        if !sess.activated {
            sess.activated = true;
            let req_opt = if sess.positioned { None } else { Some(&sess.request) };
            unsafe { position_and_activate_color_dialog(hdlg, req_opt, true) };
        }
        return 0;
    }
    if (ui_msg == WM_KEYDOWN || ui_msg == WM_SYSKEYDOWN) && wparam.0 == VK_ESCAPE.0 as usize {
        if !sess_ptr.is_null() {
            unsafe { (*sess_ptr).dismissed_by_escape = true };
        }
        let _ = unsafe { EndDialog(hdlg, 0) };
        return 1;
    }
    if ui_msg == WM_NCDESTROY && !sess_ptr.is_null() {
        let sess = unsafe { &mut *sess_ptr };
        if sess.dialog_hwnd == hdlg {
            sess.dialog_hwnd = HWND::default();
        }
    }
    0
}

/// 清理残留在当前线程/宿主窗口队列中的 `VK_ESCAPE` 键消息，防止取消取色框时穿透关闭整个截图覆盖层。
pub fn drain_pending_escape_messages(hwnd: Option<HWND>) {
    let mut msg = MSG::default();
    for _ in 0..32 {
        if !unsafe { PeekMessageW(&mut msg, hwnd, WM_KEYFIRST, WM_KEYLAST, PM_NOREMOVE).as_bool() }
        {
            break;
        }
        let is_esc = ((msg.message == WM_KEYDOWN
            || msg.message == WM_KEYUP
            || msg.message == WM_SYSKEYDOWN
            || msg.message == WM_SYSKEYUP)
            && msg.wParam.0 == VK_ESCAPE.0 as usize)
            || (msg.message == WM_CHAR && msg.wParam.0 == VK_ESCAPE.0 as usize);
        if !is_esc {
            break;
        }
        let _ = unsafe { PeekMessageW(&mut msg, hwnd, msg.message, msg.message, PM_REMOVE) };
    }
}

/// 打开增强版原生系统拾色器（[3.10] `CC_ENABLEHOOK | CC_ANYCOLOR` + TOPMOST 贴栏定位 + `WH_MSGFILTER`
/// 防 Esc 穿透 + 退出清洗键队列与恢复截图窗焦点 + 按需延迟加载 `comdlg32.dll` 零冷启预载）。
pub fn show_capture_color_dialog(req: &CaptureColorDialogRequest) -> CaptureColorDialogResult {
    type ChooseColorWFn = unsafe extern "system" fn(*mut ChooseColorWExAbi) -> i32;
    let _modal_guard = ModalSystemDialogGuard::enter();

    let Ok(hmod) = (unsafe { LoadLibraryW(w!("comdlg32.dll")) }) else {
        return CaptureColorDialogResult {
            accepted: false,
            chosen_color: None,
            dismissed_by_escape: false,
        };
    };
    let Some(proc) = (unsafe { GetProcAddress(hmod, s!("ChooseColorW")) }) else {
        return CaptureColorDialogResult {
            accepted: false,
            chosen_color: None,
            dismissed_by_escape: false,
        };
    };
    let choose_color_w: ChooseColorWFn = unsafe { std::mem::transmute(proc) };

    let mut cust = color_dialog_custom_slots()
        .lock()
        .map(|g| *g)
        .unwrap_or([COLORREF(0x00FF_FFFF); 16]);
    let mut cust_raw = cust.map(|c| c.0);
    let init_rgb = (req.initial_color.r as u32)
        | ((req.initial_color.g as u32) << 8)
        | ((req.initial_color.b as u32) << 16);

    let mut session = ActiveColorDialogSession {
        request: *req,
        dialog_hwnd: HWND::default(),
        msg_filter_hook: HHOOK::default(),
        dismissed_by_escape: false,
        positioned: false,
        activated: false,
    };
    let prev_session = ACTIVE_COLOR_DIALOG_SESSION.with(|c| {
        let prev = c.get();
        c.set(&mut session as *mut ActiveColorDialogSession);
        prev
    });
    if let Ok(hook) = unsafe {
        SetWindowsHookExW(
            WH_MSGFILTER,
            Some(color_dialog_msg_filter_proc),
            None,
            GetCurrentThreadId(),
        )
    } {
        session.msg_filter_hook = hook;
    }

    let mut cc = ChooseColorWExAbi {
        l_struct_size: std::mem::size_of::<ChooseColorWExAbi>() as u32,
        hwnd_owner: req.owner_hwnd.0,
        h_instance: std::ptr::null_mut(),
        rgb_result: init_rgb,
        lp_cust_colors: cust_raw.as_mut_ptr(),
        flags: CC_FULLOPEN_EX | CC_RGBINIT_EX | CC_ANYCOLOR_EX | CC_ENABLEHOOK_EX,
        l_cust_data: req as *const CaptureColorDialogRequest as isize,
        lpfn_hook: capture_color_dialog_hook_proc as *const c_void,
        lp_template_name: std::ptr::null(),
    };
    let ok = unsafe { choose_color_w(&mut cc) != 0 };

    if !session.msg_filter_hook.0.is_null() {
        let _ = unsafe { UnhookWindowsHookEx(session.msg_filter_hook) };
        session.msg_filter_hook = HHOOK::default();
    }
    ACTIVE_COLOR_DIALOG_SESSION.with(|c| c.set(prev_session));

    // 清洗残余 Esc 按键消息，防止取消取色框后连带关闭截图覆盖层
    if !req.owner_hwnd.0.is_null() {
        drain_pending_escape_messages(Some(req.owner_hwnd));
    }
    drain_pending_escape_messages(None);

    // 恢复截图宿主窗 TOPMOST 与前台键盘焦点
    if !req.owner_hwnd.0.is_null() && unsafe { IsWindow(Some(req.owner_hwnd)).as_bool() } {
        unsafe {
            let _ = SetWindowPos(
                req.owner_hwnd,
                Some(HWND_TOPMOST),
                0,
                0,
                0,
                0,
                SWP_NOMOVE | SWP_NOSIZE | SWP_SHOWWINDOW,
            );
            let _ = SetForegroundWindow(req.owner_hwnd);
            let _ = SetFocus(Some(req.owner_hwnd));
        }
    }

    for (dst, src) in cust.iter_mut().zip(cust_raw.iter()) {
        *dst = COLORREF(*src);
    }
    if let Ok(mut g) = color_dialog_custom_slots().lock() {
        *g = cust;
    }

    let chosen_color = if ok {
        let raw = cc.rgb_result;
        let r = (raw & 0xFF) as u8;
        let g = ((raw >> 8) & 0xFF) as u8;
        let b = ((raw >> 16) & 0xFF) as u8;
        let keep_a = if req.initial_color.a == 0 {
            255
        } else {
            req.initial_color.a
        };
        let col = MarkupColor::rgba(r, g, b, keep_a);
        persist_custom_color_if_not_test(col);
        Some(col)
    } else {
        None
    };

    CaptureColorDialogResult {
        accepted: ok,
        chosen_color,
        dismissed_by_escape: session.dismissed_by_escape,
    }
}

/// 便捷入口：供 1B 替换 `open_native_color_dialog` 裸调用，一步获得贴栏 TOPMOST + Esc 防穿透 + 焦点恢复。
pub fn open_system_color_picker_ex(
    owner_hwnd: HWND,
    initial_color: MarkupColor,
    anchor_center: (i32, i32),
    toolbar_top: i32,
    toolbar_bottom: i32,
) -> Option<MarkupColor> {
    let req = CaptureColorDialogRequest {
        owner_hwnd,
        initial_color,
        anchor_center_screen: anchor_center,
        toolbar_top_screen: toolbar_top,
        toolbar_bottom_screen: toolbar_bottom,
    };
    show_capture_color_dialog(&req).chosen_color
}

fn persist_custom_color_if_not_test(col: MarkupColor) {
    if cfg!(test) {
        return;
    }
    let ns = t3k_isolation::RuntimeNamespace::from_env();
    let app_dir = t3k_system::resolve_app_data_directory(&ns).path;
    let cfg_path = app_dir.join("config").join("config.json");
    let mut root = std::fs::read_to_string(&cfg_path)
        .ok()
        .and_then(|s| serde_json::from_str::<serde_json::Value>(&s).ok())
        .unwrap_or_else(|| serde_json::json!({}));
    let Some(obj) = root.as_object_mut() else {
        return;
    };
    let capture = obj
        .entry("capture")
        .or_insert_with(|| serde_json::json!({}));
    if let Some(c_obj) = capture.as_object_mut() {
        c_obj.insert(
            "customColor".to_string(),
            serde_json::Value::String(format!("#{:02X}{:02X}{:02X}", col.r, col.g, col.b)),
        );
    }
    if let Some(parent) = cfg_path.parent() {
        let _ = std::fs::create_dir_all(parent);
    }
    if let Ok(serialized) = serde_json::to_string_pretty(&root) {
        let _ = std::fs::write(&cfg_path, serialized);
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use t3k_capture_markup::{
        DropdownMenuPopupState, DropdownType, QrResultPopupState, SliderPopupState,
        SliderPopupType, StylePopoverPopupState, StylePopoverType, ToolbarCustomizerPopupState,
    };

    #[test]
    fn style_popover_custom_color_tenth_slot_and_opacity_work() {
        let mut ov = CaptureOverlayMultiMonitor::default();
        let mon = MonitorWorkArea::new(RectF::new(0.0, 0.0, 1920.0, 1080.0), 1.0);
        let anchor = RectF::new(200.0, 500.0, 236.0, 532.0);
        ov.set_active_popup_with_anchor(
            ActiveCapturePopup::StylePopover(StylePopoverPopupState {
                kind: StylePopoverType::ShapeFill,
                rect: PopupRect::default(),
            }),
            anchor,
        );
        let (_, hits) = layout_active_popup(&ov, anchor, mon);
        let custom_hit = hits
            .iter()
            .find(|h| matches!(h.action, PopoverHitAction::StylePickCustomColor(_)))
            .expect("10th rainbow custom color slot must be in hits");
        let cx = ((custom_hit.rect.left + custom_hit.rect.right) * 0.5) as i32;
        let cy = ((custom_hit.rect.top + custom_hit.rect.bottom) * 0.5) as i32;
        assert_eq!(
            handle_active_popup_click_ex(&mut ov, (cx, cy), anchor, mon, false),
            PopupClickOutcome::RequestCustomColor(StylePopoverType::ShapeFill)
        );

        // 点击不透明度 40%
        let op40 = hits
            .iter()
            .find(|h| matches!(h.action, PopoverHitAction::StylePickOpacity(_, 40)))
            .expect("ShapeFill must expose opacity options");
        let ox = ((op40.rect.left + op40.rect.right) * 0.5) as i32;
        let oy = ((op40.rect.top + op40.rect.bottom) * 0.5) as i32;
        assert_eq!(
            handle_active_popup_click_ex(&mut ov, (ox, oy), anchor, mon, false),
            PopupClickOutcome::Consumed
        );
        assert!((ov.preferences.current_shape_fill_color.a as i32 - 102).abs() <= 2);
    }

    #[test]
    fn clicking_outside_popup_on_other_button_dismisses_and_passes_through() {
        let mut ov = CaptureOverlayMultiMonitor::default();
        let mon = MonitorWorkArea::new(RectF::new(0.0, 0.0, 1920.0, 1080.0), 1.0);
        let anchor = RectF::new(200.0, 500.0, 236.0, 532.0);
        ov.set_active_popup_with_anchor(
            ActiveCapturePopup::DropdownMenu(DropdownMenuPopupState {
                kind: DropdownType::NumberFormat,
                ..Default::default()
            }),
            anchor,
        );
        // 点在另一颗按钮位置 (420, 515) -> 关闭并透传
        assert_eq!(
            handle_active_popup_click_ex(&mut ov, (420, 515), anchor, mon, false),
            PopupClickOutcome::DismissedAndPassthrough
        );
        assert!(!ov.active_popup.is_open());

        // 点在同一触发按钮 (215, 515) -> 关闭且消费不闪开
        ov.set_active_popup_with_anchor(
            ActiveCapturePopup::DropdownMenu(DropdownMenuPopupState {
                kind: DropdownType::NumberFormat,
                ..Default::default()
            }),
            anchor,
        );
        assert_eq!(
            handle_active_popup_click_ex(&mut ov, (215, 515), anchor, mon, false),
            PopupClickOutcome::Consumed
        );
        assert!(!ov.active_popup.is_open());
    }

    #[test]
    fn more_tools_mode_invokes_hidden_tool_and_switches_to_customizer() {
        let mut ov = CaptureOverlayMultiMonitor {
            toolbar_hidden: vec!["qrcode".to_string(), "beauty".to_string()],
            ..Default::default()
        };
        let mon = MonitorWorkArea::new(RectF::new(0.0, 0.0, 1920.0, 1080.0), 1.0);
        let anchor = RectF::new(600.0, 500.0, 632.0, 532.0);
        ov.customizer_more_mode = true;
        ov.set_active_popup_with_anchor(
            ActiveCapturePopup::ToolbarCustomizer(ToolbarCustomizerPopupState::default()),
            anchor,
        );
        let (_, hits) = layout_active_popup(&ov, anchor, mon);
        let collage = hits
            .iter()
            .find(|h| matches!(&h.action, PopoverHitAction::CustomizerInvokeMoreTool(id) if id == "collage"))
            .expect("More tools must include collage entry");
        let cx = ((collage.rect.left + collage.rect.right) * 0.5) as i32;
        let cy = ((collage.rect.top + collage.rect.bottom) * 0.5) as i32;
        assert!(matches!(
            handle_active_popup_click_ex(&mut ov, (cx, cy), anchor, mon, false),
            PopupClickOutcome::InvokeToolCommand(_)
        ));
    }

    #[test]
    fn slider_drag_updates_eraser_and_stroke_width_continuously() {
        let mut ov = CaptureOverlayMultiMonitor::default();
        let mon = MonitorWorkArea::new(RectF::new(0.0, 0.0, 1920.0, 1080.0), 1.0);
        let anchor = RectF::new(200.0, 500.0, 260.0, 532.0);
        ov.set_active_popup_with_anchor(
            ActiveCapturePopup::StylePopover(StylePopoverPopupState {
                kind: StylePopoverType::EraserStyle,
                rect: PopupRect::default(),
            }),
            anchor,
        );
        let (_, hits) = layout_active_popup(&ov, anchor, mon);
        let track = hits
            .iter()
            .find(|h| matches!(h.action, PopoverHitAction::StyleSliderTrack { .. }))
            .expect("EraserStyle must have slider track");
        let outcome = handle_active_popup_click_ex(
            &mut ov,
            (track.rect.right as i32 - 2, ((track.rect.top + track.rect.bottom) * 0.5) as i32),
            anchor,
            mon,
            false,
        );
        let PopupClickOutcome::StartedSliderDrag(drag) = outcome else {
            panic!("expected StartedSliderDrag");
        };
        assert!(ov.preferences.eraser_radius >= 55);
        handle_active_popup_slider_drag(&mut ov, drag, track.rect.left + 2.0);
        assert!(ov.preferences.eraser_radius <= 12);

        // SliderPopup continuous drag
        ov.set_active_popup_with_anchor(
            ActiveCapturePopup::SliderPopup(SliderPopupState {
                kind: SliderPopupType::StrokeWidth,
                ..Default::default()
            }),
            anchor,
        );
        let (_, sh) = layout_active_popup(&ov, anchor, mon);
        let st = sh[0].rect;
        let out2 = handle_active_popup_click_ex(
            &mut ov,
            (((st.left + st.right) * 0.5) as i32, ((st.top + st.bottom) * 0.5) as i32),
            anchor,
            mon,
            false,
        );
        assert!(matches!(out2, PopupClickOutcome::StartedSliderDrag(_)));
        assert!((ov.preferences.current_stroke_width - 14).abs() <= 2);
    }

    #[test]
    fn qr_popup_splits_multiple_codes_and_detects_safe_urls() {
        let mut ov = CaptureOverlayMultiMonitor::default();
        let mon = MonitorWorkArea::new(RectF::new(0.0, 0.0, 1920.0, 1080.0), 1.0);
        let anchor = RectF::new(300.0, 500.0, 340.0, 532.0);
        ov.set_active_popup_with_anchor(
            ActiveCapturePopup::QrResultPopup(QrResultPopupState {
                decoded_text: "https://example.com\nplain-secret-code".to_string(),
                ..Default::default()
            }),
            anchor,
        );
        let (_, hits) = layout_active_popup(&ov, anchor, mon);
        assert_eq!(
            hits.iter()
                .filter(|h| matches!(h.action, PopoverHitAction::QrCopyText(_)))
                .count(),
            2
        );
        assert_eq!(
            hits.iter()
                .filter(|h| matches!(h.action, PopoverHitAction::QrOpenUrl(_)))
                .count(),
            1
        );

        // QrOpenUrl 尊重 ctrl_held：按住 Ctrl 仅消费不关弹窗；松开 Ctrl 关闭弹窗并通知退出覆盖层
        let open_hit = hits
            .iter()
            .find(|h| matches!(h.action, PopoverHitAction::QrOpenUrl(_)))
            .expect("open url hit");
        // 先验证纯安全检查拒绝非 http/https 协议，并用 QrCopyText/QrOpenUrl 验证 ctrl_held 语义
        assert!(!is_safe_http_url("javascript:alert(1)"));
        assert!(is_safe_http_url("https://example.com"));
        let copy_hit = hits
            .iter()
            .find(|h| matches!(h.action, PopoverHitAction::QrCopyText(_)))
            .expect("copy hit");
        let cx = ((copy_hit.rect.left + copy_hit.rect.right) * 0.5) as i32;
        let cy = ((copy_hit.rect.top + copy_hit.rect.bottom) * 0.5) as i32;
        assert_eq!(
            handle_active_popup_click_ex(&mut ov, (cx, cy), anchor, mon, true),
            PopupClickOutcome::Consumed
        );
        assert!(ov.active_popup.is_open());
        assert_eq!(
            handle_active_popup_click_ex(&mut ov, (cx, cy), anchor, mon, false),
            PopupClickOutcome::CloseOverlayAfterCopy
        );
        assert!(!ov.active_popup.is_open());

        // 为避免测试期唤起系统浏览器，测试 QrOpenUrl ctrl_held 分流使用可控的 finish helper
        ov.set_active_popup_with_anchor(
            ActiveCapturePopup::QrResultPopup(QrResultPopupState {
                decoded_text: "https://example.com".to_string(),
                ..Default::default()
            }),
            anchor,
        );
        assert!(open_hit.rect.is_valid());
        assert_eq!(finish_qr_action_outcome(&mut ov, true), PopupClickOutcome::Consumed);
        assert!(ov.active_popup.is_open());
        assert_eq!(
            finish_qr_action_outcome(&mut ov, false),
            PopupClickOutcome::CloseOverlayAfterCopy
        );
        assert!(!ov.active_popup.is_open());
    }

    #[test]
    fn hover_opened_popup_click_on_same_trigger_within_450ms_locks_instead_of_closing() {
        let mut ov = CaptureOverlayMultiMonitor::default();
        let mon = MonitorWorkArea::new(RectF::new(0.0, 0.0, 1920.0, 1080.0), 1.0);
        let anchor = RectF::new(200.0, 500.0, 236.0, 532.0);
        ov.set_active_popup_with_anchor(
            ActiveCapturePopup::DropdownMenu(DropdownMenuPopupState {
                kind: DropdownType::NumberFormat,
                ..Default::default()
            }),
            anchor,
        );
        // 模拟悬停自动展开弹窗：紧接着在 450ms 保护期内点同一触发按钮，应转为锁定常驻而不闪关
        ov.hover_menu.mark_opened_by_hover(
            crate::capture::live_window::hover_menu::HoverMenuTarget::Dropdown(
                DropdownType::NumberFormat,
            ),
            anchor,
        );
        assert_eq!(
            handle_active_popup_click_ex(&mut ov, (215, 515), anchor, mon, false),
            PopupClickOutcome::Consumed
        );
        assert!(
            ov.active_popup.is_open(),
            "click within 450ms hover-protect window must lock popup open"
        );
        assert!(!ov.hover_menu.opened_by_hover);

        // 锁定后再点同一触发按钮则正常收起
        assert_eq!(
            handle_active_popup_click_ex(&mut ov, (215, 515), anchor, mon, false),
            PopupClickOutcome::Consumed
        );
        assert!(!ov.active_popup.is_open());
    }

    #[test]
    fn color_dialog_position_prefers_below_toolbar_and_flips_above_near_bottom() {
        let work = RectI::new(0, 0, 1920, 1040);
        // 中部工具栏 -> 紧贴下方 10px 弹出
        let (x1, y1) = compute_color_dialog_position((450, 320), (800, 400), 360, 404, work);
        assert_eq!(x1, 800 - 225);
        assert_eq!(y1, 414);

        // 靠近屏幕底部的工具栏 -> 下方不足，自动翻转至工具栏上方 10px
        let (x2, y2) = compute_color_dialog_position((450, 320), (1900, 960), 940, 984, work);
        assert_eq!(x2, 1920 - 450 - 10);
        assert_eq!(y2, 940 - 320 - 10);
    }
}
