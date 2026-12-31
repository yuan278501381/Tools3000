//! 录屏悬浮控制条 (`Tools3000_RecordingIndicator`) 与穿透录制边框 (`Tools3000_RecordingIndicatorBorder`) 渲染器。
//!
//! 1:1 复刻原正式版 `RecordingIndicator.cpp` 视觉与光学细节：
//! - Layered 窗口绘制前严格 `Clear(0,0,0,0)` Premultiplied 透明底 + `FloatingGlassBar` 7 层柔影；
//! - 5 档材质（`solid`/`warm`/`mica`/`mica_alt`/`acrylic`）+ 深浅主题 + 全局主题色 + WCAG AAA 高对比度；
//! - 左侧 6 点微晶拖拽手柄 + 珊瑚红/琥珀金脉冲圆点 + 等宽 `tabular-nums` 计时器 + 可选分辨率/帧数；
//! - 系统声音 & 麦克风独立开关 + 真实三段渐变动态电平柱 (`sys_level_norm` / `mic_level_norm`)；
//! - 录制中快速标注画笔入口、按键回显开关、置底、快照、暂停/继续、醒目红停止胶囊、迷你折叠/展开；
//! - 完成态快捷浮岛 (`INDICATOR_COMPLETED_WIDTH=448`: 钉选 GIF / 打开文件夹 / 复制文件 / 关闭)；
//! - 全量 16 语种文案 (`OverlayI18n`) + RTL 镜像，0 英文硬编码、0 ASCII 假按钮、0 Unicode Emoji。

use std::f32::consts::TAU;
use std::mem::size_of;
use std::path::Path;

use t3k_capture_record::RecordState;
use t3k_graphics::{
    ButtonPillState, ColorF, GLASS_SHADOW_PAD_BOTTOM_DIP, GLASS_SHADOW_PAD_SIDE_DIP,
    GLASS_SHADOW_PAD_TOP_DIP, GlassBackdropContext, GlassPanelStyle, RectF, RectI, SizeF,
    VectorIconId, draw_button_pill, draw_glass_panel, draw_separator, draw_stop_action_pill,
};
use windows::Win32::Foundation::{HWND, LPARAM, LRESULT, POINT, WPARAM};
use windows::Win32::Graphics::Direct2D::Common::{D2D1_COLOR_F, D2D1_GRADIENT_STOP};
use windows::Win32::Graphics::Direct2D::{
    D2D1_DRAW_TEXT_OPTIONS_CLIP, D2D1_ELLIPSE, D2D1_EXTEND_MODE_CLAMP, D2D1_GAMMA_2_2,
    D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES, ID2D1RenderTarget,
};
use windows::Win32::Graphics::DirectWrite::{
    DWRITE_FONT_FEATURE, DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES, DWRITE_TEXT_RANGE,
};
use windows::Win32::Graphics::Gdi::{
    GetMonitorInfoW, MONITOR_DEFAULTTONEAREST, MONITORINFO, MonitorFromPoint,
};
use windows::Win32::UI::WindowsAndMessaging::{
    DefWindowProcW, DestroyWindow, GetCursorPos, GetSystemMetrics, HTTRANSPARENT, IDC_ARROW,
    IDC_HAND, SM_CXSCREEN, SM_CYSCREEN, WM_CLOSE, WM_DESTROY, WM_ERASEBKGND, WM_NCHITTEST,
};
use windows_numerics::{Matrix3x2, Vector2};

use crate::native_win::{
    TextDrawOptions, color_to_d2d, compute_effective_ui_scale_for_point,
    draw_themed_text_with_options_d2d, make_backdrop_query, query_primary_work_area,
    render_vector_icon_d2d, with_overlay_gfx,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};
use crate::theme_sync::{OverlayThemeHub, to_graphics_material};

use super::metrics::{
    BORDER_STROKE_PX, BarLayoutInput, INDICATOR_BTN_RADIUS, INDICATOR_CORNER_RADIUS,
    INDICATOR_HEIGHT, INDICATOR_MIN_WIDTH, IndicatorButton, RecordingBarLayout,
    clamp_panel_to_work_area, compute_border_outer_rect, compute_completed_bar_layout,
    compute_mini_bar_layout, compute_recording_bar_anchor_pos, compute_recording_bar_layout,
    compute_saving_bar_layout, format_duration_hms, format_frame_counter_text,
    scaled_indicator_metric, should_allow_recording_bar_resize,
    should_recenter_recording_bar_on_resize,
};
use super::{
    CLASS_RECORDING_BORDER, CLASS_RECORDING_INDICATOR, RecordingIndicator, recording_bar_wnd_proc,
};

pub(super) fn query_work_area_at_point(pt: (i32, i32)) -> RectI {
    let mon = unsafe {
        MonitorFromPoint(
            POINT { x: pt.0, y: pt.1 },
            MONITOR_DEFAULTTONEAREST,
        )
    };
    let mut mi = MONITORINFO {
        cbSize: size_of::<MONITORINFO>() as u32,
        ..Default::default()
    };
    if !mon.is_invalid() && unsafe { GetMonitorInfoW(mon, &mut mi).as_bool() } {
        let rc = mi.rcWork;
        if rc.right > rc.left && rc.bottom > rc.top {
            return RectI::new(rc.left, rc.top, rc.right, rc.bottom);
        }
    }
    query_primary_work_area()
}

pub(super) fn is_cursor_inside_rect(panel_rect: RectI) -> bool {
    if !panel_rect.is_valid() {
        return false;
    }
    let mut pt = POINT::default();
    if unsafe { GetCursorPos(&mut pt) }.is_err() {
        return false;
    }
    pt.x >= panel_rect.left
        && pt.x < panel_rect.right
        && pt.y >= panel_rect.top
        && pt.y < panel_rect.bottom
}

fn measure_ui_text_width(gfx: Option<&SharedGraphics>, text: &str, size_dip: f32, weight: TextWeight) -> f32 {
    if text.is_empty() {
        return 0.0;
    }
    let Some(gfx) = gfx else {
        return text.chars().count() as f32 * (size_dip * 0.58);
    };
    let i18n = OverlayI18n::global();
    let family = i18n.preferred_font_family();
    let locale = i18n.dwrite_locale();
    let rtl = i18n.is_rtl();
    let Ok(fmt) = gfx
        .create_text_format_styled_raw(
            family,
            locale,
            size_dip,
            weight,
            TextAlign::Leading,
            TextParaAlign::Center,
            rtl,
            false,
            false,
        )
        .or_else(|_| {
            gfx.create_text_format_styled_raw(
                "Segoe UI",
                locale,
                size_dip,
                weight,
                TextAlign::Leading,
                TextParaAlign::Center,
                rtl,
                false,
                false,
            )
        })
    else {
        return text.chars().count() as f32 * (size_dip * 0.58);
    };
    gfx.measure_text_width(text, &fmt)
        .unwrap_or_else(|| text.chars().count() as f32 * (size_dip * 0.58))
}

fn should_hide_indicator_in_capture(completed: bool) -> bool {
    if completed {
        return false;
    }
    crate::capture_visibility::should_exclude_from_capture(
        crate::capture_visibility::OverlayCaptureVisibilityCategory::RecordingIndicator,
    )
}

/// 渲染穿透录制边框窗 (`Tools3000_RecordingIndicatorBorder`)：
/// - `WS_EX_TOPMOST | WS_EX_LAYERED | WS_EX_TRANSPARENT | WS_EX_TOOLWINDOW | WS_EX_NOACTIVATE` +
///   按 `/recording/hideIndicatorInCapture` 联动 `WDA_EXCLUDEFROMCAPTURE`；
/// - 边框画在外扩矩形外，绝不侵占录制区域内像素；支持圆角参数与录制红/暂停琥珀呼吸态。
pub(super) fn render_border_window_locked(guard: &mut RecordingIndicator, now_ms: u64) {
    let tgt = guard.border.target_rect;
    if tgt.width() <= 0 || tgt.height() <= 0 {
        return;
    }
    let stroke_px = guard.border.stroke_thickness_px.max(BORDER_STROKE_PX);
    let outer_rect = compute_border_outer_rect(tgt, stroke_px);
    let is_rec = matches!(guard.state, RecordState::Recording);
    let is_paused = matches!(guard.state, RecordState::Paused);
    let corner_r = guard.border_corner_radius.max(0.0);
    // 单一事实源：与 apply_category_display_affinity 保持完全一致，杜绝每帧 WDA_EXCLUDEFROMCAPTURE <-> WDA_NONE 乒乓闪烁
    let hide_from_rec = should_hide_indicator_in_capture(false);

    let Ok(b_hwnd) = crate::dcomp_surface::ensure_dcomp_popup_window(
        &mut guard.border_hwnd_raw,
        CLASS_RECORDING_BORDER,
        "Tools3000 Recording Border",
        Some(border_wnd_proc),
        IDC_ARROW,
        outer_rect,
        true,          // WS_EX_NOREDIRECTIONBITMAP | WS_EX_LAYERED | WS_EX_TRANSPARENT 物理点击穿透
        true,          // WS_EX_NOACTIVATE
        hide_from_rec, // 读取 /recording/hideIndicatorInCapture
        0,
    ) else {
        return;
    };
    crate::capture_visibility::apply_category_display_affinity(
        b_hwnd,
        crate::capture_visibility::OverlayCaptureVisibilityCategory::RecordingIndicator,
    );

    // 1.2 秒呼吸周期
    let phase = ((now_ms % 1200) as f32) / 1200.0;
    let pulse = 0.5 + 0.5 * (phase * TAU).sin();
    let alpha = if is_rec {
        0.64 + 0.34 * pulse
    } else if is_paused {
        0.58 + 0.32 * pulse
    } else {
        0.82
    };

    let _ = crate::dcomp_surface::present_dcomp_or_layered_d2d_window(
        crate::dcomp_surface::OverlaySurfaceTier::StaticSurface,
        "recording_indicator_border",
        b_hwnd,
        outer_rect,
        0,
        255,
        true,
        None,
        |_gfx, rt, _palette, _| {
            let w = outer_rect.width().max(1) as f32;
            let h = outer_rect.height().max(1) as f32;
            let bw = stroke_px as f32;
            let base_col = if is_paused {
                ColorF::rgba(0.96, 0.62, 0.04, alpha)
            } else {
                ColorF::rgba(0.937, 0.267, 0.267, alpha)
            };
            let half = bw * 0.5;
            let stroke_rc = rect_f(half, half, w - half, h - half);

            unsafe {
                let clear = D2D1_COLOR_F {
                    r: 0.0,
                    g: 0.0,
                    b: 0.0,
                    a: 0.0,
                };
                rt.Clear(Some(&clear));
                if let Ok(br) = rt.CreateSolidColorBrush(&color_to_d2d(base_col), None) {
                    if corner_r > 0.5 {
                        let rr = rounded_rect(stroke_rc, corner_r + half);
                        rt.DrawRoundedRectangle(&rr, &br, bw, None);
                    } else {
                        rt.DrawRectangle(&stroke_rc, &br, bw, None);
                    }
                }
            }
        },
    );
}

/// 组装当前状态下的文本与逻辑布局，并执行防抽搐护栏与多屏工作区安全夹紧。
pub(super) fn sync_and_render_bar_window_locked(guard: &mut RecordingIndicator, now_ms: u64) {
    let i18n = OverlayI18n::global();
    let rtl = i18n.is_rtl();
    let is_paused = guard.state == RecordState::Paused;
    let counting_down = guard.floating_bar.countdown_remaining_sec > 0
        || guard.state == RecordState::Countdown;

    let timer_txt = if counting_down {
        guard.floating_bar.countdown_remaining_sec.max(1).to_string()
    } else {
        format_duration_hms(guard.floating_bar.elapsed_ms)
    };

    let tgt = guard.border.target_rect;
    let (res_w_px, res_h_px) = if tgt.width() > 0 && tgt.height() > 0 {
        (tgt.width(), tgt.height())
    } else {
        unsafe {
            (
                GetSystemMetrics(SM_CXSCREEN).max(1),
                GetSystemMetrics(SM_CYSCREEN).max(1),
            )
        }
    };
    let res_txt = format!("{res_w_px}×{res_h_px}");

    let status_txt = if guard.saving {
        i18n.tr("保存中...", "SAVING...")
    } else if guard.completed {
        i18n.tr("已保存", "SAVED")
    } else if counting_down {
        "READY".to_string()
    } else if is_paused {
        "PAUSED".to_string()
    } else {
        "REC".to_string()
    };

    let frame_txt = if counting_down || guard.saving || guard.completed {
        String::new()
    } else if guard.window_capture_mode && guard.target_window_minimized {
        i18n.tr("已最小化", "Minimized")
    } else if guard.storage_warning && guard.estimated_remaining_sec >= 0 {
        format!("~{}m", (guard.estimated_remaining_sec / 60).max(1))
    } else if guard.performance_limited && guard.effective_fps > 0.1 {
        format!("{:.0} fps", guard.effective_fps)
    } else {
        format_frame_counter_text(guard.frame_count, i18n)
    };
    let bg_label = i18n.tr("后台", "Bg");
    let saving_detail = i18n.tr("正在写入文件", "Finalizing file");

    let desired_layout = with_overlay_gfx(|gfx| {
        build_layout_for_state(
            Some(gfx),
            guard,
            &status_txt,
            &timer_txt,
            &res_txt,
            &frame_txt,
            &bg_label,
            &saving_detail,
            counting_down,
            is_paused,
            rtl,
        )
    })
    .unwrap_or_else(|| {
        build_layout_for_state(
            None,
            guard,
            &status_txt,
            &timer_txt,
            &res_txt,
            &frame_txt,
            &bg_label,
            &saving_detail,
            counting_down,
            is_paused,
            rtl,
        )
    });

    // 确定当前面板所在屏幕与有效缩放
    let cur_panel = guard.floating_bar.bar_rect;
    let anchor_pt = if cur_panel.is_valid() {
        (
            cur_panel.left + cur_panel.width() / 2,
            cur_panel.top + cur_panel.height() / 2,
        )
    } else {
        (tgt.left + tgt.width() / 2, tgt.top + tgt.height() / 2)
    };
    let ui_scale = compute_effective_ui_scale_for_point(anchor_pt).max(0.85);
    guard.ui_scale = ui_scale;
    let work_area = query_work_area_at_point(anchor_pt);

    let desired_logical_w = desired_layout.total_logical_width.max(120);
    let pointer_hovering =
        guard.hovered_button != IndicatorButton::None || is_cursor_inside_rect(cur_panel);
    let has_pressed = guard.pressed_button != IndicatorButton::None;

    let effective_logical_w = if guard.logical_width <= 0
        || guard.completed
        || guard.saving
        || guard.collapsed_mini
        || should_allow_recording_bar_resize(
            guard.is_dragging,
            pointer_hovering,
            has_pressed,
            guard.logical_width,
            desired_logical_w,
        )
    {
        desired_logical_w
    } else {
        guard.logical_width
    };
    guard.logical_width = effective_logical_w;

    // 若宽度因防抽搐护栏保持不变，重算同步最终布局（或直接按 effective_logical_w 裁剪）
    let mut active_layout = desired_layout;
    if active_layout.total_logical_width != effective_logical_w {
        active_layout.total_logical_width = effective_logical_w;
    }

    let panel_phys_w = scaled_indicator_metric(effective_logical_w, ui_scale);
    let panel_phys_h = scaled_indicator_metric(INDICATOR_HEIGHT, ui_scale);

    let (panel_x, panel_y) = if !cur_panel.is_valid() || guard.bar_hwnd_raw == 0 {
        compute_recording_bar_anchor_pos(
            if tgt.width() > 0 && tgt.height() > 0 {
                Some(tgt)
            } else {
                None
            },
            work_area,
            panel_phys_w,
            panel_phys_h,
            ui_scale,
        )
    } else if should_recenter_recording_bar_on_resize(
        guard.is_dragging,
        pointer_hovering,
        has_pressed,
    ) && cur_panel.width() != panel_phys_w
    {
        let center_x = cur_panel.left + cur_panel.width() / 2;
        clamp_panel_to_work_area(
            center_x - panel_phys_w / 2,
            cur_panel.top,
            panel_phys_w,
            panel_phys_h,
            work_area,
        )
    } else {
        clamp_panel_to_work_area(
            cur_panel.left,
            cur_panel.top,
            panel_phys_w,
            panel_phys_h,
            work_area,
        )
    };

    let panel_scr = RectI::new(
        panel_x,
        panel_y,
        panel_x + panel_phys_w,
        panel_y + panel_phys_h,
    );
    guard.floating_bar.bar_rect = panel_scr;
    guard.active_layout = active_layout.clone();

    let pad_x_phys = (GLASS_SHADOW_PAD_SIDE_DIP * ui_scale).round() as i32;
    let pad_t_phys = (GLASS_SHADOW_PAD_TOP_DIP * ui_scale).round() as i32;
    let pad_b_phys = (GLASS_SHADOW_PAD_BOTTOM_DIP * ui_scale).round() as i32;
    let win_rect = RectI::new(
        panel_scr.left - pad_x_phys,
        panel_scr.top - pad_t_phys,
        panel_scr.right + pad_x_phys,
        panel_scr.bottom + pad_b_phys,
    );

    let hide_from_rec = should_hide_indicator_in_capture(guard.completed);
    let Ok(bar_hwnd) = crate::dcomp_surface::ensure_dcomp_popup_window(
        &mut guard.bar_hwnd_raw,
        CLASS_RECORDING_INDICATOR,
        "Tools3000 Recording Indicator",
        Some(recording_bar_wnd_proc),
        IDC_HAND,
        win_rect,
        false,
        true,
        hide_from_rec,
        0,
    ) else {
        return;
    };
    if !guard.completed {
        crate::capture_visibility::apply_category_display_affinity(
            bar_hwnd,
            crate::capture_visibility::OverlayCaptureVisibilityCategory::RecordingIndicator,
        );
    }

    let snap = OverlayThemeHub::global().snapshot();
    let mut bq = make_backdrop_query(win_rect, &snap);
    bq.is_dragging = guard.is_dragging;

    let render_snapshot = BarRenderParams {
        layout: active_layout,
        ui_scale,
        status_txt,
        timer_txt,
        res_txt,
        frame_txt,
        bg_label,
        saving_detail,
        completed_file_name: file_name_from_path(&guard.completed_file_path),
        is_paused,
        counting_down,
        saving: guard.saving,
        completed: guard.completed,
        completed_is_gif: guard.completed_is_gif,
        collapsed_mini: guard.collapsed_mini,
        mic_muted: guard.floating_bar.mic_muted,
        sys_muted: guard.floating_bar.sys_muted,
        mic_level_norm: guard.floating_bar.mic_level_norm,
        sys_level_norm: guard.floating_bar.sys_level_norm,
        keycast_enabled: guard.floating_bar.keycast_enabled,
        annotator_active: guard.annotator_active,
        window_in_background: guard.window_in_background,
        hovered_button: guard.hovered_button,
        pressed_button: guard.pressed_button,
        now_ms,
        pulse_origin_ms: guard.pulse_origin_ms,
    };

    let _ = crate::dcomp_surface::present_dcomp_or_layered_glass_window(
        crate::dcomp_surface::OverlaySurfaceTier::StaticSurface,
        "recording_indicator_bar",
        bar_hwnd,
        win_rect,
        INDICATOR_CORNER_RADIUS as i32,
        255,
        true,
        Some(true),
        Some(&bq),
        |gfx, rt, palette, style, bg_ctx| {
            let adj_bg_ctx = bg_ctx.map(|ctx| GlassBackdropContext {
                blurred_bitmap: ctx.blurred_bitmap.clone(),
                canvas_origin: t3k_graphics::PointF::new(0.0, 0.0),
                canvas_size: SizeF::new(
                    win_rect.width() as f32 / ui_scale,
                    win_rect.height() as f32 / ui_scale,
                ),
            });
            let gp_style = GlassPanelStyle {
                overlay_style: style,
                material: to_graphics_material(snap.surface_material),
                is_dark: palette.is_dark,
                shadow_scale: 1.0,
                fast_interactive_mode: false,
            };
            draw_recording_bar_scene_d2d(
                gfx,
                rt,
                palette,
                &gp_style,
                adj_bg_ctx.as_ref(),
                snap.capabilities.transparency_enabled,
                &render_snapshot,
                i18n,
            );
        },
    );
}

#[allow(clippy::too_many_arguments)]
pub(crate) fn build_layout_for_state(
    gfx: Option<&SharedGraphics>,
    guard: &RecordingIndicator,
    status_txt: &str,
    timer_txt: &str,
    res_txt: &str,
    frame_txt: &str,
    bg_label: &str,
    saving_detail: &str,
    counting_down: bool,
    is_paused: bool,
    rtl: bool,
) -> RecordingBarLayout {
    if guard.saving {
        let sw = measure_ui_text_width(gfx, status_txt, 13.0, TextWeight::Bold);
        let tw = measure_ui_text_width(gfx, timer_txt, 13.0, TextWeight::Bold);
        let dw = measure_ui_text_width(gfx, saving_detail, 12.2, TextWeight::Medium);
        return compute_saving_bar_layout(sw, tw, dw, rtl);
    }
    if guard.completed {
        return compute_completed_bar_layout(guard.completed_is_gif, rtl);
    }
    if guard.collapsed_mini {
        let tw = measure_ui_text_width(gfx, timer_txt, 13.0, TextWeight::Bold);
        return compute_mini_bar_layout(tw, counting_down, rtl);
    }
    let sw = measure_ui_text_width(gfx, status_txt, 12.5, TextWeight::Bold);
    let tw = measure_ui_text_width(gfx, timer_txt, 13.0, TextWeight::Bold);
    let rw = measure_ui_text_width(gfx, res_txt, 12.2, TextWeight::Medium);
    let fw = measure_ui_text_width(gfx, frame_txt, 12.2, TextWeight::Medium);
    let bg_w = measure_ui_text_width(gfx, bg_label, 12.0, TextWeight::SemiBold);
    compute_recording_bar_layout(&BarLayoutInput {
        status_w: sw,
        time_w: tw,
        res_w: rw,
        frame_w: fw,
        status_is_paused: is_paused,
        counting_down,
        show_sys_audio: guard.system_audio_active,
        show_mic: guard.microphone_active,
        show_send_to_back: guard.window_capture_mode,
        bg_label_w: bg_w,
        rtl,
        _marker: "",
    })
}

pub(crate) fn file_name_from_path(path: &str) -> String {
    if path.trim().is_empty() {
        return String::new();
    }
    Path::new(path)
        .file_name()
        .and_then(|s| s.to_str())
        .unwrap_or("")
        .to_string()
}

pub struct BarRenderParams {
    pub layout: RecordingBarLayout,
    pub ui_scale: f32,
    pub status_txt: String,
    pub timer_txt: String,
    pub res_txt: String,
    pub frame_txt: String,
    pub bg_label: String,
    pub saving_detail: String,
    pub completed_file_name: String,
    pub is_paused: bool,
    pub counting_down: bool,
    pub saving: bool,
    pub completed: bool,
    pub completed_is_gif: bool,
    pub collapsed_mini: bool,
    pub mic_muted: bool,
    pub sys_muted: bool,
    pub mic_level_norm: f32,
    pub sys_level_norm: f32,
    pub keycast_enabled: bool,
    pub annotator_active: bool,
    pub window_in_background: bool,
    pub hovered_button: IndicatorButton,
    pub pressed_button: IndicatorButton,
    pub now_ms: u64,
    pub pulse_origin_ms: u64,
}

/// 纯绘制入口：在 Premultiplied 透明底板上绘制完整 `FloatingGlassBar` 录屏悬浮控制条（供实机窗口与 M5 离屏快照复用）。
#[allow(clippy::too_many_arguments)]
pub fn draw_recording_bar_scene_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    palette: &t3k_graphics::ThemePalette,
    gp_style: &GlassPanelStyle,
    bg_ctx: Option<&GlassBackdropContext>,
    transparency_enabled: bool,
    params: &BarRenderParams,
    i18n: &OverlayI18n,
) {
    let ui_scale = params.ui_scale.max(0.85);
    // 严格保留 DComp StaticSurface::BeginDraw 预设的图集偏移矩阵 origin_xf，严禁裸覆盖抹零！
    let mut origin_xf = Matrix3x2::identity();
    unsafe {
        rt.GetTransform(&mut origin_xf);
    }
    let scale_xf = Matrix3x2 {
        m11: ui_scale,
        m12: 0.0,
        m21: 0.0,
        m22: ui_scale,
        m31: 0.0,
        m32: 0.0,
    };
    let base_xf = scale_xf * origin_xf;
    unsafe {
        rt.SetTransform(&base_xf);
        let clear = D2D1_COLOR_F {
            r: 0.0,
            g: 0.0,
            b: 0.0,
            a: 0.0,
        };
        rt.Clear(Some(&clear));
    }

    let pad_x = GLASS_SHADOW_PAD_SIDE_DIP;
    let pad_t = GLASS_SHADOW_PAD_TOP_DIP;
    let pw = params
        .layout
        .total_logical_width
        .max(INDICATOR_MIN_WIDTH.min(168)) as f32;
    let ph = INDICATOR_HEIGHT as f32;
    let panel_local = RectF::new(pad_x, pad_t, pad_x + pw, pad_t + ph);

    draw_glass_panel(
        rt,
        panel_local,
        INDICATOR_CORNER_RADIUS,
        gp_style,
        palette,
        bg_ctx,
        transparency_enabled,
    );

    // 将坐标原点平移至面板逻辑左上角 `(pad_x, pad_t)`，同时应用 `m11 = m22 = ui_scale` 逻辑缩放矩阵；
    // 1:1 对齐 `main:RecordingIndicator.cpp`：后续所有坐标、矢量图标及 `draw_themed_text_with_options_d2d`
    // 均位于 DIP 逻辑坐标系下，严禁二次乘以 `ui_scale`（否则高 DPI 会触发二次放大爆框）。
    let panel_local_xf = Matrix3x2 {
        m11: ui_scale,
        m12: 0.0,
        m21: 0.0,
        m22: ui_scale,
        m31: pad_x * ui_scale,
        m32: pad_t * ui_scale,
    };
    let panel_xf = panel_local_xf * origin_xf;
    unsafe {
        rt.SetTransform(&panel_xf);
    }

    let layout = &params.layout;
    let text_opts = TextDrawOptions {
        respect_text_scale: false,
        ellipsis: true,
        wrap: false,
        ..Default::default()
    };

    // 1. 左侧 6 点微晶拖拽手柄（saving 态不显示）
    if layout.grip_rect.is_valid() {
        let grip_hov = params.hovered_button == IndicatorButton::Grip;
        let grip_col = if grip_hov {
            palette.grip_dot_hover
        } else {
            palette.grip_dot_idle
        };
        draw_six_grip_dots(rt, layout.grip_rect, grip_col);
    }

    // 2. 状态呼吸脉冲圆点（珊瑚红 / 琥珀金 / 翡翠绿 / 主题强调色）
    let phase = ((params.now_ms.saturating_sub(params.pulse_origin_ms) % 1200) as f32) / 1200.0;
    let pulse = 0.55 + 0.45 * (phase * TAU).sin();
    if params.saving {
        let aura = palette.accent.with_alpha(0.16 + 0.18 * pulse);
        let core = palette.accent.with_alpha(0.86 + 0.14 * pulse);
        draw_status_dot(rt, layout.dot_center, aura, core, false);
    } else if params.completed {
        let aura = ColorF::rgba(0.06, 0.72, 0.44, 0.24);
        let core = ColorF::rgba(0.06, 0.72, 0.44, 1.0);
        draw_status_dot(rt, layout.dot_center, aura, core, true);
    } else if params.is_paused {
        // 完整条暂停态由状态徽章替代红点，仅迷你折叠态保留琥珀圆点
        if params.collapsed_mini {
            let aura = ColorF::rgba(0.96, 0.62, 0.04, 0.22 + 0.10 * pulse);
            let core = ColorF::rgba(0.96, 0.62, 0.04, 1.0);
            draw_status_dot(rt, layout.dot_center, aura, core, false);
        }
    } else {
        let aura = ColorF::rgba(0.937, 0.267, 0.267, 0.18 + 0.18 * pulse);
        let core = ColorF::rgba(0.937, 0.267, 0.267, 0.92 + 0.08 * pulse);
        draw_status_dot(rt, layout.dot_center, aura, core, true);
    }

    if params.saving {
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &params.status_txt,
            layout.status_rect,
            palette.primary_text,
            13.0,
            TextWeight::Bold,
            TextAlign::Leading,
            TextParaAlign::Center,
            &text_opts,
        );
        draw_tabular_timer_text(gfx, rt, &params.timer_txt, layout.time_rect, palette.primary_text, i18n);
        if let Some(sx) = layout.sep_primary_x {
            draw_separator(rt, sx, 11.0, ph - 11.0, 1.0, palette.is_dark);
        }
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &params.saving_detail,
            layout.secondary_text_rect,
            palette.secondary_text,
            12.2,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            &text_opts,
        );
        unsafe { rt.SetTransform(&origin_xf); }
        return;
    }

    if params.completed {
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &params.status_txt,
            layout.status_rect,
            palette.primary_text,
            12.8,
            TextWeight::Bold,
            TextAlign::Leading,
            TextParaAlign::Center,
            &text_opts,
        );
        draw_tabular_timer_text(gfx, rt, &params.timer_txt, layout.time_rect, palette.primary_text, i18n);
        if let Some(sx) = layout.sep_primary_x {
            draw_separator(rt, sx, 11.0, ph - 11.0, 1.0, palette.is_dark);
        }

        let (done_hint, is_hover_hint) = match params.hovered_button {
            IndicatorButton::PinGif if params.completed_is_gif => (i18n.tr("贴图播放 GIF", "Pin GIF"), true),
            IndicatorButton::OpenFolder => (i18n.tr("打开所在文件夹", "Show in Folder"), true),
            IndicatorButton::CopyFile => (i18n.tr("复制录屏文件", "Copy Video File"), true),
            IndicatorButton::Close => (i18n.tr("关闭提示条", "Dismiss"), true),
            _ => (
                if params.completed_file_name.is_empty() {
                    i18n.tr("录屏文件就绪", "Video Ready")
                } else {
                    params.completed_file_name.clone()
                },
                false,
            ),
        };
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &done_hint,
            layout.secondary_text_rect,
            if is_hover_hint {
                palette.primary_text
            } else {
                palette.secondary_text
            },
            12.2,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            &text_opts,
        );
        if let Some(sx) = layout.sep_action_x {
            draw_separator(rt, sx, 9.0, ph - 9.0, 1.0, palette.is_dark);
        }

        if params.completed_is_gif && layout.pin_gif_btn.is_valid() {
            draw_icon_action_btn(
                gfx,
                rt,
                palette,
                layout.pin_gif_btn,
                VectorIconId::ActionPin,
                params.hovered_button == IndicatorButton::PinGif,
                params.pressed_button == IndicatorButton::PinGif,
                false,
            );
        }
        draw_icon_action_btn(
            gfx,
            rt,
            palette,
            layout.open_folder_btn,
            VectorIconId::ActionOpenFolder,
            params.hovered_button == IndicatorButton::OpenFolder,
            params.pressed_button == IndicatorButton::OpenFolder,
            false,
        );
        draw_icon_action_btn(
            gfx,
            rt,
            palette,
            layout.copy_file_btn,
            VectorIconId::ActionCopy,
            params.hovered_button == IndicatorButton::CopyFile,
            params.pressed_button == IndicatorButton::CopyFile,
            false,
        );
        draw_icon_action_btn(
            gfx,
            rt,
            palette,
            layout.close_btn,
            VectorIconId::ActionClose,
            params.hovered_button == IndicatorButton::Close,
            params.pressed_button == IndicatorButton::Close,
            false,
        );

        unsafe { rt.SetTransform(&origin_xf); }
        return;
    }

    if params.collapsed_mini {
        let timer_col = if params.is_paused {
            ColorF::rgba(0.96, 0.72, 0.24, 1.0)
        } else {
            palette.primary_text
        };
        draw_tabular_timer_text(gfx, rt, &params.timer_txt, layout.time_rect, timer_col, i18n);
        if let Some(sx) = layout.sep_action_x {
            draw_separator(rt, sx, 9.0, ph - 9.0, 1.0, palette.is_dark);
        }
        if layout.pause_btn.is_valid() {
            draw_icon_action_btn(
                gfx,
                rt,
                palette,
                layout.pause_btn,
                if params.is_paused {
                    VectorIconId::ActionRecordStart
                } else {
                    VectorIconId::ActionRecordPause
                },
                params.hovered_button == IndicatorButton::Pause,
                params.is_paused || params.pressed_button == IndicatorButton::Pause,
                false,
            );
        }
        draw_stop_btn(
            gfx,
            rt,
            layout.stop_btn,
            params.hovered_button == IndicatorButton::Stop
                || params.pressed_button == IndicatorButton::Stop,
        );
        draw_icon_action_btn(
            gfx,
            rt,
            palette,
            layout.mini_toggle_btn,
            VectorIconId::ActionExpand,
            params.hovered_button == IndicatorButton::MiniToggle,
            params.pressed_button == IndicatorButton::MiniToggle,
            false,
        );
        unsafe { rt.SetTransform(&origin_xf); }
        return;
    }

    // 3. 完整录屏态：状态胶囊 + 等宽计时器 + 分辨率/帧数或悬停提示
    draw_status_badge_chip(gfx, rt, palette, layout.status_rect, &params.status_txt, params.is_paused, params.counting_down);

    let timer_col = if params.is_paused {
        if palette.is_high_contrast {
            palette.accent_text
        } else if palette.is_dark {
            ColorF::rgb_u8(253, 224, 130, 0.98)
        } else {
            ColorF::rgb_u8(180, 83, 9, 0.98)
        }
    } else {
        palette.primary_text
    };
    draw_tabular_timer_text(gfx, rt, &params.timer_txt, layout.time_rect, timer_col, i18n);

    if let Some(sx) = layout.sep_primary_x {
        draw_separator(rt, sx, 12.0, ph - 12.0, 1.0, palette.is_dark);
    }

    let hover_hint = resolve_live_hover_hint(params, i18n);
    if !hover_hint.is_empty() {
        let left = layout.res_rect.left.min(layout.frame_rect.left);
        let right = layout.res_rect.right.max(layout.frame_rect.right);
        let hint_rc = RectF::new(left, 0.0, right.max(left + 20.0), ph);
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &hover_hint,
            hint_rc,
            palette.primary_text,
            12.2,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            &text_opts,
        );
    } else {
        draw_themed_text_with_options_d2d(
            gfx,
            rt,
            &params.res_txt,
            layout.res_rect,
            palette.secondary_text,
            12.2,
            TextWeight::Medium,
            TextAlign::Leading,
            TextParaAlign::Center,
            &text_opts,
        );
        if layout.frame_rect.width() > 4.0 && !params.frame_txt.is_empty() {
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                &params.frame_txt,
                layout.frame_rect,
                palette.muted_text,
                12.0,
                TextWeight::Medium,
                TextAlign::Leading,
                TextParaAlign::Center,
                &text_opts,
            );
        }
    }

    // 4. 系统声音 & 麦克风独立矢量开关 + 动态三段广播电平柱
    if !params.counting_down {
        if layout.sys_audio_btn.is_valid() {
            draw_audio_meter_button(
                gfx,
                rt,
                palette,
                layout.sys_audio_btn,
                VectorIconId::ActionSpeaker,
                VectorIconId::ActionSpeakerMuted,
                params.sys_level_norm,
                params.sys_muted,
                params.hovered_button == IndicatorButton::SysAudio
                    || params.pressed_button == IndicatorButton::SysAudio,
            );
        }
        if layout.mic_btn.is_valid() {
            draw_audio_meter_button(
                gfx,
                rt,
                palette,
                layout.mic_btn,
                VectorIconId::ActionMic,
                VectorIconId::ActionMicMuted,
                params.mic_level_norm,
                params.mic_muted,
                params.hovered_button == IndicatorButton::Mic
                    || params.pressed_button == IndicatorButton::Mic,
            );
        }
    }

    if let Some(sx) = layout.sep_action_x {
        draw_separator(rt, sx, 9.0, ph - 9.0, 1.0, palette.is_dark);
    }

    // 5. 右侧完整功能矢量按钮组（严格按 layout.is_valid() 绘制，1:1 对齐 main）
    if !params.counting_down {
        if layout.annotator_btn.is_valid() {
            draw_icon_action_btn(
                gfx,
                rt,
                palette,
                layout.annotator_btn,
                VectorIconId::ActionAnnotator,
                params.hovered_button == IndicatorButton::Annotator,
                params.annotator_active || params.pressed_button == IndicatorButton::Annotator,
                false,
            );
        }
        if layout.keycast_btn.is_valid() {
            draw_icon_action_btn(
                gfx,
                rt,
                palette,
                layout.keycast_btn,
                VectorIconId::ActionKeycast,
                params.hovered_button == IndicatorButton::Keycast,
                params.keycast_enabled || params.pressed_button == IndicatorButton::Keycast,
                false,
            );
        }
        if layout.send_to_back_btn.is_valid() {
            let bg_hov = params.hovered_button == IndicatorButton::SendToBack;
            let bg_act = params.window_in_background
                || params.pressed_button == IndicatorButton::SendToBack;
            draw_button_pill(
                rt,
                layout.send_to_back_btn,
                INDICATOR_BTN_RADIUS,
                &ButtonPillState {
                    is_hovered: bg_hov,
                    is_active: bg_act,
                    is_danger: false,
                    is_confirm: false,
                    alpha: 1.0,
                },
                palette,
            );
            draw_themed_text_with_options_d2d(
                gfx,
                rt,
                &params.bg_label,
                layout.send_to_back_btn,
                if bg_act {
                    palette.accent_text
                } else {
                    palette.secondary_text
                },
                12.0,
                TextWeight::SemiBold,
                TextAlign::Center,
                TextParaAlign::Center,
                &TextDrawOptions {
                    respect_text_scale: false,
                    ellipsis: false,
                    wrap: false,
                    ..Default::default()
                },
            );
        }
        if layout.shortcuts_btn.is_valid() {
            let sc_hov = params.hovered_button == IndicatorButton::Shortcuts;
            let sc_act = params.pressed_button == IndicatorButton::Shortcuts;
            draw_button_pill(
                rt,
                layout.shortcuts_btn,
                INDICATOR_BTN_RADIUS,
                &ButtonPillState {
                    is_hovered: sc_hov,
                    is_active: sc_act,
                    is_danger: false,
                    is_confirm: false,
                    alpha: 1.0,
                },
                palette,
            );
            let dot_col = if sc_act {
                palette.accent_text
            } else if sc_hov {
                palette.icon_hover
            } else {
                palette.icon_default
            };
            if let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(dot_col), None) } {
                let cx = (layout.shortcuts_btn.left + layout.shortcuts_btn.right) * 0.5;
                let cy = (layout.shortcuts_btn.top + layout.shortcuts_btn.bottom) * 0.5;
                for i in [-1.0_f32, 0.0, 1.0] {
                    unsafe {
                        rt.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: Vector2 {
                                    x: cx + i * 5.0,
                                    y: cy,
                                },
                                radiusX: 1.4,
                                radiusY: 1.4,
                            },
                            &br,
                        );
                    }
                }
            }
        }
        draw_icon_action_btn(
            gfx,
            rt,
            palette,
            layout.snapshot_btn,
            VectorIconId::ActionSnapshot,
            params.hovered_button == IndicatorButton::Snapshot,
            params.pressed_button == IndicatorButton::Snapshot,
            false,
        );
        draw_icon_action_btn(
            gfx,
            rt,
            palette,
            layout.pause_btn,
            if params.is_paused {
                VectorIconId::ActionRecordStart
            } else {
                VectorIconId::ActionRecordPause
            },
            params.hovered_button == IndicatorButton::Pause,
            params.is_paused || params.pressed_button == IndicatorButton::Pause,
            false,
        );
    }

    draw_stop_btn(
        gfx,
        rt,
        layout.stop_btn,
        params.hovered_button == IndicatorButton::Stop
            || params.pressed_button == IndicatorButton::Stop,
    );

    if layout.mini_toggle_btn.is_valid() {
        draw_icon_action_btn(
            gfx,
            rt,
            palette,
            layout.mini_toggle_btn,
            VectorIconId::ActionCollapse,
            params.hovered_button == IndicatorButton::MiniToggle,
            params.pressed_button == IndicatorButton::MiniToggle,
            false,
        );
    }

    unsafe {
        rt.SetTransform(&origin_xf);
    }
}

fn draw_six_grip_dots(rt: &ID2D1RenderTarget, grip_rect: RectF, color: ColorF) {
    let Ok(br) = (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(color), None) }) else {
        return;
    };
    let cx = (grip_rect.left + grip_rect.right) * 0.5;
    let cy = (grip_rect.top + grip_rect.bottom) * 0.5;
    for col in [-2.2_f32, 2.2_f32] {
        for row in [-5.0_f32, 0.0_f32, 5.0_f32] {
            unsafe {
                rt.FillEllipse(
                    &D2D1_ELLIPSE {
                        point: Vector2 {
                            x: cx + col,
                            y: cy + row,
                        },
                        radiusX: 1.25,
                        radiusY: 1.25,
                    },
                    &br,
                );
            }
        }
    }
}

fn draw_status_dot(
    rt: &ID2D1RenderTarget,
    center: (f32, f32),
    aura: ColorF,
    core: ColorF,
    with_specular: bool,
) {
    let pt = Vector2 {
        x: center.0,
        y: center.1,
    };
    unsafe {
        if let Ok(aura_br) = rt.CreateSolidColorBrush(&color_to_d2d(aura), None) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: pt,
                    radiusX: 8.5,
                    radiusY: 8.5,
                },
                &aura_br,
            );
        }
        if let Ok(core_br) = rt.CreateSolidColorBrush(&color_to_d2d(core), None) {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: pt,
                    radiusX: 4.3,
                    radiusY: 4.3,
                },
                &core_br,
            );
        }
        if with_specular
            && let Ok(spec_br) =
                rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.42)), None)
        {
            rt.FillEllipse(
                &D2D1_ELLIPSE {
                    point: Vector2 {
                        x: center.0 - 0.9,
                        y: center.1 - 1.1,
                    },
                    radiusX: 1.2,
                    radiusY: 1.2,
                },
                &spec_br,
            );
        }
    }
}

fn draw_status_badge_chip(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    palette: &t3k_graphics::ThemePalette,
    status_rect: RectF,
    text: &str,
    is_paused: bool,
    counting_down: bool,
) {
    let chip_h = 20.0_f32;
    let chip_top = (INDICATOR_HEIGHT as f32 - chip_h) * 0.5;
    let chip_rc = rect_f(
        status_rect.left - 3.0,
        chip_top,
        status_rect.right - 2.0,
        chip_top + chip_h,
    );
    let (bg_col, txt_col) = if palette.is_high_contrast {
        (palette.chip_bg, palette.chip_text)
    } else if is_paused {
        (
            ColorF::rgb_u8(245, 158, 11, if palette.is_dark { 0.18 } else { 0.12 }),
            if palette.is_dark {
                ColorF::rgb_u8(253, 224, 130, 0.98)
            } else {
                ColorF::rgb_u8(180, 83, 9, 0.98)
            },
        )
    } else if counting_down {
        (palette.accent_soft_bg, palette.accent_text)
    } else {
        (
            ColorF::rgb_u8(244, 63, 94, if palette.is_dark { 0.18 } else { 0.10 }),
            if palette.is_dark {
                ColorF::rgb_u8(254, 195, 205, 0.98)
            } else {
                ColorF::rgb_u8(190, 18, 60, 0.98)
            },
        )
    };
    if chip_rc.right > chip_rc.left + 8.0
        && let Ok(bg_br) = (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(bg_col), None) })
    {
        unsafe {
            rt.FillRoundedRectangle(&rounded_rect(chip_rc, 10.0), &bg_br);
        }
    }
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        text,
        status_rect,
        txt_col,
        12.0,
        TextWeight::Bold,
        TextAlign::Center,
        TextParaAlign::Center,
        &TextDrawOptions {
            respect_text_scale: false,
            ellipsis: true,
            wrap: false,
            ..Default::default()
        },
    );
}

fn draw_tabular_timer_text(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    timer_txt: &str,
    rect: RectF,
    color: ColorF,
    i18n: &OverlayI18n,
) {
    if timer_txt.is_empty() || rect.width() <= 1.0 {
        return;
    }
    let family = i18n.preferred_font_family();
    let locale = i18n.dwrite_locale();
    let Ok(fmt) = gfx
        .create_text_format_styled_raw(
            family,
            locale,
            13.0,
            TextWeight::Bold,
            TextAlign::Leading,
            TextParaAlign::Center,
            false,
            false,
            false,
        )
        .or_else(|_| {
            gfx.create_text_format_styled_raw(
                "Segoe UI",
                "en-US",
                13.0,
                TextWeight::Bold,
                TextAlign::Leading,
                TextParaAlign::Center,
                false,
                false,
                false,
            )
        })
    else {
        return;
    };
    let Ok(br) = (unsafe { rt.CreateSolidColorBrush(&color_to_d2d(color), None) }) else {
        return;
    };
    let wide: Vec<u16> = timer_txt.encode_utf16().collect();
    unsafe {
        if let Ok(layout) =
            gfx.dwrite_factory
                .CreateTextLayout(&wide, &fmt, rect.width().max(1.0), rect.height().max(1.0))
        {
            if let Ok(typo) = gfx.dwrite_factory.CreateTypography() {
                let _ = typo.AddFontFeature(DWRITE_FONT_FEATURE {
                    nameTag: DWRITE_FONT_FEATURE_TAG_TABULAR_FIGURES,
                    parameter: 1,
                });
                let _ = layout.SetTypography(
                    &typo,
                    DWRITE_TEXT_RANGE {
                        startPosition: 0,
                        length: wide.len() as u32,
                    },
                );
            }
            rt.DrawTextLayout(
                Vector2 {
                    x: rect.left,
                    y: rect.top,
                },
                &layout,
                &br,
                D2D1_DRAW_TEXT_OPTIONS_CLIP,
            );
        }
    }
}

#[allow(clippy::too_many_arguments)]
fn draw_icon_action_btn(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    palette: &t3k_graphics::ThemePalette,
    rc: RectF,
    icon: VectorIconId,
    is_hovered: bool,
    is_active: bool,
    is_danger: bool,
) {
    if !rc.is_valid() {
        return;
    }
    draw_button_pill(
        rt,
        rc,
        INDICATOR_BTN_RADIUS,
        &ButtonPillState {
            is_hovered,
            is_active,
            is_danger,
            is_confirm: false,
            alpha: 1.0,
        },
        palette,
    );
    let icon_col = if is_danger {
        palette.danger_text
    } else if is_active {
        palette.accent_text
    } else if is_hovered {
        palette.icon_hover
    } else {
        palette.icon_default
    };
    render_vector_icon_d2d(gfx, rt, icon, rc, icon_col, None);
}

#[allow(clippy::too_many_arguments)]
fn draw_audio_meter_button(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    palette: &t3k_graphics::ThemePalette,
    rc: RectF,
    active_icon: VectorIconId,
    muted_icon: VectorIconId,
    level_norm: f32,
    muted: bool,
    hovered: bool,
) {
    if !rc.is_valid() {
        return;
    }
    draw_button_pill(
        rt,
        rc,
        INDICATOR_BTN_RADIUS,
        &ButtonPillState {
            is_hovered: hovered,
            is_active: !muted && level_norm > 0.05,
            is_danger: muted,
            is_confirm: false,
            alpha: 1.0,
        },
        palette,
    );

    if muted {
        let icon_col = ColorF::rgba(0.95, 0.25, 0.36, 1.0);
        render_vector_icon_d2d(gfx, rt, muted_icon, rc, icon_col, None);
        return;
    }

    let icon_rc = RectF::new(rc.left + 1.0, rc.top + 1.0, rc.right - 6.0, rc.bottom - 1.0);
    let icon_col = if hovered {
        palette.icon_hover
    } else {
        palette.icon_default
    };
    render_vector_icon_d2d(gfx, rt, active_icon, icon_rc, icon_col, None);

    // 广播级三段渐变垂直电平柱（绿 -> 琥珀 -> 珊瑚红）
    let meter_left = rc.right - 5.0;
    let meter_right = rc.right - 2.0;
    let meter_top = rc.top + 4.0;
    let meter_bot = rc.bottom - 4.0;
    let track_col = if palette.is_dark {
        ColorF::rgba(1.0, 1.0, 1.0, 0.12)
    } else {
        ColorF::rgb_u8(15, 23, 42, 0.10)
    };
    unsafe {
        if let Ok(track_br) = rt.CreateSolidColorBrush(&color_to_d2d(track_col), None) {
            rt.FillRoundedRectangle(
                &rounded_rect(rect_f(meter_left, meter_top, meter_right, meter_bot), 1.5),
                &track_br,
            );
        }
        let norm = level_norm.clamp(0.0, 1.0);
        if norm > 0.005 {
            let fill_top = meter_bot - norm * (meter_bot - meter_top);
            let fill_rc = rounded_rect(rect_f(meter_left, fill_top, meter_right, meter_bot), 1.5);
            let stops = [
                D2D1_GRADIENT_STOP {
                    position: 0.0,
                    color: color_to_d2d(ColorF::rgb_u8(244, 63, 94, 1.0)),
                },
                D2D1_GRADIENT_STOP {
                    position: 0.45,
                    color: color_to_d2d(ColorF::rgb_u8(251, 191, 36, 1.0)),
                },
                D2D1_GRADIENT_STOP {
                    position: 1.0,
                    color: color_to_d2d(ColorF::rgb_u8(16, 185, 129, 1.0)),
                },
            ];
            let props = D2D1_LINEAR_GRADIENT_BRUSH_PROPERTIES {
                startPoint: Vector2 {
                    x: meter_left,
                    y: meter_top,
                },
                endPoint: Vector2 {
                    x: meter_left,
                    y: meter_bot,
                },
            };
            if let Ok(sc) =
                rt.CreateGradientStopCollection(&stops, D2D1_GAMMA_2_2, D2D1_EXTEND_MODE_CLAMP)
                && let Ok(grad) = rt.CreateLinearGradientBrush(&props, None, &sc)
            {
                rt.FillRoundedRectangle(&fill_rc, &grad);
            }
        }
    }
}

fn draw_stop_btn(gfx: &SharedGraphics, rt: &ID2D1RenderTarget, rc: RectF, hovered: bool) {
    if !rc.is_valid() {
        return;
    }
    draw_stop_action_pill(rt, rc, INDICATOR_BTN_RADIUS, hovered, 1.0);
    render_vector_icon_d2d(
        gfx,
        rt,
        VectorIconId::ActionRecordStop,
        rc,
        ColorF::rgba(1.0, 1.0, 1.0, 0.98),
        None,
    );
}

fn resolve_live_hover_hint(params: &BarRenderParams, i18n: &OverlayI18n) -> String {
    match params.hovered_button {
        IndicatorButton::SysAudio => {
            if params.sys_muted {
                i18n.tr("取消系统静音", "Unmute Audio")
            } else {
                i18n.tr("静音系统声音", "Mute Audio")
            }
        }
        IndicatorButton::Mic => {
            if params.mic_muted {
                i18n.tr("取消麦克风静音", "Unmute Mic")
            } else {
                i18n.tr("静音麦克风", "Mute Mic")
            }
        }
        IndicatorButton::Annotator => i18n.tr("标注", "Annotate"),
        IndicatorButton::Keycast => i18n.tr("录屏按键回显开关", "Toggle Keycast"),
        IndicatorButton::SendToBack => {
            if params.window_in_background {
                i18n.tr("后台录制中", "Recording in Background")
            } else {
                i18n.tr("置底后台录制", "Send to Back")
            }
        }
        IndicatorButton::Shortcuts => i18n.tr("编辑快捷键", "Edit shortcuts"),
        IndicatorButton::Snapshot => i18n.tr("抓拍高清截图", "Take Snapshot"),
        IndicatorButton::Pause => {
            if params.is_paused {
                i18n.tr("继续录制", "Resume")
            } else {
                i18n.tr("暂停录制", "Pause")
            }
        }
        IndicatorButton::Stop => {
            if params.counting_down {
                i18n.tr("取消倒计时", "Cancel Countdown")
            } else {
                i18n.tr("结束并保存", "Stop & Save")
            }
        }
        IndicatorButton::MiniToggle => i18n.tr("折叠为迷你条", "Collapse to Bar"),
        _ => String::new(),
    }
}

unsafe extern "system" fn border_wnd_proc(
    hwnd: HWND,
    msg: u32,
    wparam: WPARAM,
    lparam: LPARAM,
) -> LRESULT {
    match msg {
        WM_NCHITTEST => LRESULT(HTTRANSPARENT as isize),
        WM_ERASEBKGND => LRESULT(1),
        WM_CLOSE => {
            let _ = unsafe { DestroyWindow(hwnd) };
            LRESULT(0)
        }
        WM_DESTROY => {
            if let Ok(mut guard) = super::state_lock().try_lock()
                && guard.border_hwnd_raw == hwnd.0 as usize
            {
                guard.border_hwnd_raw = 0;
            }
            LRESULT(0)
        }
        _ => unsafe { DefWindowProcW(hwnd, msg, wparam, lparam) },
    }
}
