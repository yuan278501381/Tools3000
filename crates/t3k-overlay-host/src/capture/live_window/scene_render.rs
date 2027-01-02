//! 截屏主场景纯 GPU 外扩美壳预览、选区裁剪矢量标注与首次引导渲染管线 (`scene_render.rs`)。
//!
//! 职责（不触碰白名单外 `hud_renderer.rs`，并在 `live_window/mod.rs` 渲染管线直连全部 Sub-wave 1A 能力）：
//! 1. 纯中性暗色遮罩 `rgba(0, 0, 0, 0.50)` + 圆角抗锯齿开孔 + 美化外壳外扩同步挖洞 + 弹簧平滑 `snap_rect`；
//! 2. 美化外壳开启时接入 `draw_beauty_shell_gpu_preview_d2d`（纯 GPU 外扩、原图 1:1 原位绝不压扁，
//!    先在选区裁剪层内绘翻译与标注，再套外扩美壳/撕裂裁切，100% 与导出同构！）；
//! 3. 常规与非模态标注统一调用 `draw_markup_elements_clipped_d2d` 传入选区矩形/圆角裁剪，
//!    彻底消灭标注越界溢出暗幕与聚光灯全屏二次压黑；
//! 4. 支持独立 1:1 长画布滚卷缩放视口绘制 + 右侧极简滚动指示条；
//! 5. 统一 `CornerRadiusHelper::corner_handles_for_pixel_radius` 绘制 Figma 内角圆角手柄；
//! 6. 历史活画布顶部微晶状态徽章与 `CaptureFirstRunGuide` 首次截图微晶引导胶囊绘制。

use std::cell::RefCell;
use std::sync::atomic::{AtomicU64, Ordering};

use t3k_capture_grab::{HitArea, OverlayLifecycleState};
use t3k_capture_markup::expand_canvas::build_default_checkerboard_preview;
use t3k_capture_markup::{
    BeautyShellOptions, MarkupElement, MarkupPreferences, MarkupTool, PointI, RotationSnapResult,
    hit_test_elements_with_context,
};
use t3k_graphics::first_run_guide::{
    CaptureFirstRunGuideState, FirstRunGuideLabels,
};
use t3k_graphics::{
    CaptureHudPalette, ColorF, CornerRadiusHelper, FloatingOverlayStyle, GlassBackdropContext,
    ImageBuf, RectF, RectI, SurfaceMaterial, ThemePalette,
};
use t3k_system::RuntimeCapabilitiesSnapshot;
use windows::Win32::Graphics::Direct2D::{
    D2D1_COMBINE_MODE_EXCLUDE, D2D1_ELLIPSE, ID2D1RenderTarget,
};
use windows::Win32::Graphics::Direct2D::Common::D2D1_COLOR_F;
use windows_numerics::Vector2;

use crate::capture::inplace_translate_flow::InPlaceTranslateMode;
use crate::capture::live_window::hud_renderer::CaptureSceneRenderInput;
use crate::capture::live_window::popover_widgets::{
    draw_cached_dimmed_backdrop_with_hole_opt_d2d, draw_cached_frozen_canvas_opt_d2d,
    draw_cached_frozen_subrect_opt_d2d, draw_capture_first_run_guide_d2d,
};
use crate::capture::live_window::toolbar_layout::{
    CaptureToolbarLayoutResult, RecordToolbarExtras, ToolbarAvoidanceExtras, ToolbarExtraContext,
    ToolbarLayoutInput, solve_toolbar_layout_with_avoidance,
};
use crate::capture::markup_d2d::{
    compute_beauty_shell_outer_rect, draw_active_inline_text_editor_d2d,
    draw_beauty_shell_gpu_preview_subrect_d2d, draw_markup_elements_clipped_with_overlay_d2d,
    draw_text_replace_overlay_d2d, draw_watermark_preview_d2d,
};
use crate::capture::markup_d2d_handles::{
    draw_brush_cursor_circle_d2d, draw_number_ghost_cursor_d2d, draw_rotation_angle_bubble_d2d,
};
use crate::native_win::{
    TextDrawOptions, color_to_d2d, crop_image_buf, draw_image_buf_d2d,
    draw_themed_text_with_options_d2d, now_epoch_ms, rect_f_to_d2d,
};
use crate::overlay_i18n::OverlayI18n;
use crate::render::bitmap_cache::{D2dBitmapCache, compute_image_buf_cache_key};
use crate::render::d2d::{SharedGraphics, TextAlign, TextParaAlign, TextWeight, rect_f, rounded_rect};

/// 工具栏布局脏签名缓存（对标 `main` `toolbarLayoutValid`：选区/模式/工具/属性/语言/避让未变时 0 重算布局）。
#[derive(Debug, Clone)]
struct ToolbarLayoutCacheEntry {
    sig_lo: u64,
    sig_hi: u64,
    selection: RectI,
    result: CaptureToolbarLayoutResult,
}

thread_local! {
    static TOOLBAR_LAYOUT_CACHE: RefCell<Option<ToolbarLayoutCacheEntry>> = const { RefCell::new(None) };
    static MODELESS_BASE_BITMAP_CACHE: RefCell<D2dBitmapCache> = RefCell::new(D2dBitmapCache::default());
}

/// 清空非模态独立标注（拼图/长图/贴图/重标注）GPU 瓦片底图与棋盘格缓存，在关闭会话冷路径归还显存。
pub fn clear_modeless_base_bitmap_cache() {
    MODELESS_BASE_BITMAP_CACHE.with(|c| c.borrow_mut().clear());
}

static TOOLBAR_LAYOUT_SOLVE_COUNT: AtomicU64 = AtomicU64::new(0);

/// 清空工具栏布局脏签名缓存（会话关闭、配置热变更或显示拓扑变更时调用）。
pub fn clear_toolbar_layout_cache() {
    TOOLBAR_LAYOUT_CACHE.with(|cell| *cell.borrow_mut() = None);
}

#[cfg(test)]
pub(crate) fn toolbar_layout_solve_count() -> u64 {
    TOOLBAR_LAYOUT_SOLVE_COUNT.load(Ordering::Relaxed)
}

#[inline]
fn fnv_mix(h: &mut u64, v: u64) {
    *h ^= v;
    *h = h.wrapping_mul(0x0100_0000_01b3);
}

#[inline]
fn fnv_mix_bytes(h: &mut u64, bytes: &[u8]) {
    fnv_mix(h, bytes.len() as u64);
    for &b in bytes {
        *h ^= b as u64;
        *h = h.wrapping_mul(0x0100_0000_01b3);
    }
}

#[inline]
fn fnv_mix_color(h: &mut u64, c: t3k_capture_markup::MarkupColor) {
    fnv_mix(
        h,
        ((c.r as u64) << 24) | ((c.g as u64) << 16) | ((c.b as u64) << 8) | (c.a as u64),
    );
}

#[inline]
fn fnv_mix_rect_f(h: &mut u64, r: RectF) {
    fnv_mix(h, r.left.to_bits() as u64);
    fnv_mix(h, r.top.to_bits() as u64);
    fnv_mix(h, r.right.to_bits() as u64);
    fnv_mix(h, r.bottom.to_bits() as u64);
}

fn hash_markup_prefs(h: &mut u64, p: &MarkupPreferences) {
    fnv_mix(h, p.current_tool as u64);
    fnv_mix_color(h, p.current_color);
    fnv_mix(h, p.current_stroke_width as u64);
    fnv_mix(h, p.current_line_style as u64);
    fnv_mix(h, p.current_fill_mode as u64);
    fnv_mix(h, p.current_element_corner_radius.to_bits() as u64);
    fnv_mix(h, p.current_smooth_curve as u64);
    fnv_mix(h, p.current_outline_width as u64);
    fnv_mix(h, p.current_shape_border_enabled as u64);
    fnv_mix_color(h, p.current_shape_fill_color);
    fnv_mix(h, p.current_shape_border_width as u64);
    fnv_mix_color(h, p.current_shape_border_color);
    fnv_mix(h, p.current_arrow_shadow as u64);
    fnv_mix(h, p.current_arrow_outline_width as u64);
    fnv_mix_color(h, p.current_arrow_outline_color);
    fnv_mix(h, p.current_arrow_style as u64);
    fnv_mix(h, p.current_start_cap as u64);
    fnv_mix(h, p.current_end_cap as u64);
    fnv_mix(h, p.current_line_arrow_enabled as u64);
    fnv_mix(h, p.last_pen_slot_tool as u64);
    fnv_mix(h, p.current_mosaic_type as u64);
    fnv_mix(h, p.effect_freehand_mode as u64);
    fnv_mix(h, p.effect_brush_width as u64);
    fnv_mix(h, p.eraser_radius as u64);
    fnv_mix(h, p.current_text_markup_mode as u64);
    fnv_mix(h, p.current_number_shape as u64);
    fnv_mix(h, p.current_number_format as u64);
    fnv_mix(h, p.current_number_hide_label as u64);
    fnv_mix(h, p.current_number_size_scale.to_bits() as u64);
    fnv_mix(h, p.current_spotlight_dim_alpha.to_bits() as u64);
    fnv_mix(h, p.current_spotlight_ellipse as u64);
    fnv_mix(h, p.current_spotlight_border as u64);
    fnv_mix(h, p.magnifier_callout_mode as u64);
    fnv_mix(h, p.current_magnifier_callout_style as u64);
    fnv_mix(h, p.current_magnifier_shape as u64);
    fnv_mix(h, p.magnifier_show_badge as u64);
    fnv_mix(h, p.dynamic_magnifier_scale.to_bits() as u64);
    fnv_mix(h, p.dynamic_magnifier_radius as u64);
    fnv_mix_color(h, p.current_magnifier_color);
    fnv_mix_bytes(h, p.current_text_font_family.as_bytes());
    fnv_mix(h, p.current_text_bold as u64);
    fnv_mix(h, p.current_text_italic as u64);
    fnv_mix(h, p.current_text_underline as u64);
    fnv_mix(h, p.current_text_align as u64);
    fnv_mix(h, p.current_text_outline as u64);
    fnv_mix_color(h, p.current_text_outline_color);
    fnv_mix(h, p.current_text_box_border as u64);
    fnv_mix_color(h, p.current_text_box_border_color);
    fnv_mix(h, p.current_text_box_border_width.to_bits() as u64);
    fnv_mix(h, p.current_text_box_border_style as u64);
    fnv_mix(h, p.current_text_box_corner_radius.to_bits() as u64);
    fnv_mix(h, p.current_text_box_fill as u64);
    fnv_mix_color(h, p.current_text_box_fill_color);
    fnv_mix(h, p.current_text_shadow as u64);
    fnv_mix(h, p.current_curved_text_mode as u64);
    fnv_mix(h, p.current_curved_text_show_path as u64);
    fnv_mix(h, p.current_curved_text_show_end_dots as u64);
    fnv_mix(h, p.current_curved_text_path_style as u64);
    fnv_mix(h, p.current_text_color_target as u64);
    fnv_mix(h, p.has_custom_color as u64);
    fnv_mix_color(h, p.custom_color);
}

fn hash_beauty_opts(h: &mut u64, b: &BeautyShellOptions) {
    fnv_mix(h, b.enabled as u64);
    fnv_mix(h, b.style as u64);
    fnv_mix(h, b.mac_theme as u64);
    fnv_mix(h, b.padding as u64);
    fnv_mix(h, b.corner_radius.to_bits() as u64);
    fnv_mix(h, b.shadow_radius.to_bits() as u64);
    fnv_mix(h, b.shadow_opacity.to_bits() as u64);
    fnv_mix(h, b.shadow_offset_y as u64);
    fnv_mix(h, b.bg_type as u64);
    fnv_mix(h, b.torn_edges_mask as u64);
    fnv_mix(h, b.minimal_frame_show_shadow as u64);
    fnv_mix(h, b.minimal_frame_border as u64);
}

fn compute_toolbar_layout_signature(
    input: &ToolbarLayoutInput<'_>,
    record_extras: RecordToolbarExtras,
    translate_mode: Option<InPlaceTranslateMode>,
    extra: &ToolbarExtraContext<'_>,
    avoidance: ToolbarAvoidanceExtras,
) -> (u64, u64) {
    let mut h1: u64 = 0xcbf2_9ce4_8422_2325;
    let mut h2: u64 = 0x8422_2325_cbf2_9ce4;
    fnv_mix(&mut h1, input.selection.left as u64);
    fnv_mix(&mut h1, input.selection.top as u64);
    fnv_mix(&mut h1, input.selection.right as u64);
    fnv_mix(&mut h1, input.selection.bottom as u64);
    fnv_mix(&mut h1, input.mode as u64);
    fnv_mix(&mut h1, input.lifecycle as u64);
    fnv_mix(&mut h1, input.active_tool.map_or(0xFF, |t| t as u64));
    fnv_mix(&mut h1, input.can_undo as u64);
    fnv_mix(&mut h1, input.can_redo as u64);
    fnv_mix(&mut h1, input.has_annotations as u64);
    fnv_mix(&mut h1, input.beauty_enabled as u64);
    fnv_mix(&mut h1, input.watermark_enabled as u64);
    fnv_mix(&mut h1, input.aspect_ratio as u64);
    fnv_mix(&mut h1, input.has_custom_origin as u64);
    fnv_mix(&mut h1, input.custom_origin.x.to_bits() as u64);
    fnv_mix(&mut h1, input.custom_origin.y.to_bits() as u64);
    fnv_mix(&mut h1, input.is_customizer_open as u64);
    fnv_mix(&mut h1, input.record_format_idx as u64);
    fnv_mix(&mut h1, input.record_fps as u64);
    fnv_mix(&mut h1, input.record_bitrate_mbps as u64);
    fnv_mix(&mut h1, input.record_studio_mode as u64);
    fnv_mix(&mut h1, input.record_mic as u64);
    fnv_mix(&mut h1, input.record_sys as u64);
    fnv_mix(&mut h1, record_extras.scope_idx as u64);
    fnv_mix(&mut h1, record_extras.show_click_effects as u64);
    fnv_mix(&mut h1, record_extras.zoom_effect_mode as u64);
    fnv_mix(&mut h1, record_extras.include_keycast as u64);
    fnv_mix(&mut h1, record_extras.beauty_shadow as u64);
    fnv_mix(&mut h1, translate_mode.map_or(0xFF, |m| m as u64));
    fnv_mix(&mut h1, OverlayI18n::global().current_language() as u64);

    if let Some((ax, ay, below)) = extra.locked_anchor {
        fnv_mix(&mut h1, 1);
        fnv_mix(&mut h1, ax.to_bits() as u64);
        fnv_mix(&mut h1, ay.to_bits() as u64);
        fnv_mix(&mut h1, below as u64);
    } else {
        fnv_mix(&mut h1, 0);
    }
    fnv_mix(&mut h1, extra.selection_corner_radius.to_bits() as u64);
    fnv_mix(&mut h1, extra.has_saved_invert as u64);
    fnv_mix(&mut h1, extra.is_modeless as u64);
    fnv_mix_bytes(&mut h1, extra.record_mic_label.as_bytes());
    fnv_mix_rect_f(&mut h1, avoidance.size_hud_rect);
    fnv_mix(&mut h1, avoidance.show_shortcut_hints as u64);
    if let Some(sh) = avoidance.shortcut_hint_rect {
        fnv_mix(&mut h1, 1);
        fnv_mix_rect_f(&mut h1, sh);
    } else {
        fnv_mix(&mut h1, 0);
    }

    hash_markup_prefs(&mut h2, input.prefs);
    if let Some(bo) = extra.beauty_options {
        fnv_mix(&mut h2, 1);
        hash_beauty_opts(&mut h2, bo);
    } else {
        fnv_mix(&mut h2, 0);
    }
    fnv_mix(&mut h2, input.toolbar_order.len() as u64);
    for id in input.toolbar_order {
        fnv_mix_bytes(&mut h2, id.as_bytes());
    }
    fnv_mix(&mut h2, input.toolbar_hidden.len() as u64);
    for id in input.toolbar_hidden {
        fnv_mix_bytes(&mut h2, id.as_bytes());
    }
    fnv_mix(&mut h2, input.monitors.len() as u64);
    for m in input.monitors {
        fnv_mix_rect_f(&mut h2, m.bounds);
        fnv_mix(&mut h2, m.dpi_scale.to_bits() as u64);
    }
    (h1, h2)
}

/// 带脏签名缓存的工具栏布局求解入口：输入未变化（如内联打字/闪烁光标/画布操作）直接 O(1) 复用上帧结果。
pub fn solve_toolbar_layout_cached(
    input: &ToolbarLayoutInput<'_>,
    record_extras: RecordToolbarExtras,
    translate_mode: Option<InPlaceTranslateMode>,
    extra: &ToolbarExtraContext<'_>,
    avoidance: ToolbarAvoidanceExtras,
) -> CaptureToolbarLayoutResult {
    let (sig_lo, sig_hi) =
        compute_toolbar_layout_signature(input, record_extras, translate_mode, extra, avoidance);
    if let Some(hit) = TOOLBAR_LAYOUT_CACHE.with(|cell| {
        cell.borrow()
            .as_ref()
            .filter(|e| e.sig_lo == sig_lo && e.sig_hi == sig_hi && e.selection == input.selection)
            .map(|e| e.result.clone())
    }) {
        return hit;
    }
    TOOLBAR_LAYOUT_SOLVE_COUNT.fetch_add(1, Ordering::Relaxed);
    let solved = solve_toolbar_layout_with_avoidance(
        input,
        record_extras,
        translate_mode,
        extra,
        avoidance,
    );
    TOOLBAR_LAYOUT_CACHE.with(|cell| {
        *cell.borrow_mut() = Some(ToolbarLayoutCacheEntry {
            sig_lo,
            sig_hi,
            selection: input.selection,
            result: solved.clone(),
        });
    });
    solved
}

/// 场景渲染扩展快照（携带弹簧平滑吸附框、长画布滚卷、历史活画布、局部脏裁剪区与首次引导状态）。
pub struct SceneRenderExtras<'a> {
    pub smoothed_snap_rect: Option<RectF>,
    pub clip_rect_local: Option<RectF>,
    pub is_long_canvas: bool,
    pub long_canvas_scroll_y: f32,
    pub long_canvas_zoom: f32,
    pub history_recall_active: bool,
    pub history_recall_index: usize,
    pub history_total: usize,
    pub corner_radius_hovered_idx: Option<usize>,
    pub corner_radius_dragging: bool,
    pub first_run_guide: Option<(&'a CaptureFirstRunGuideState, &'a FirstRunGuideLabels, &'a str, &'a str)>,
    pub floating_style: FloatingOverlayStyle,
    pub material: SurfaceMaterial,
    pub backdrop: Option<&'a GlassBackdropContext>,
    pub caps: &'a RuntimeCapabilitiesSnapshot,
    pub lifecycle: OverlayLifecycleState,
    /// 当前激活标注工具与 UI 偏好快照（用于实时双环笔刷光标 D-09 与幽灵序号预览 D-15）。
    pub active_tool: Option<MarkupTool>,
    pub prefs: &'a MarkupPreferences,
    pub next_number_value: i32,
    pub is_busy_interacting: bool,
    pub has_open_popup: bool,
    /// 旋转拖拽实时磁吸角度（驱动角度气泡 D-05）。
    pub rotating_snap: Option<(u64, RotationSnapResult)>,
}

/// 渲染主场景：完整融合纯 GPU 外扩美壳、选区裁剪标注、圆角抗锯齿开孔、内角圆角手柄、长画布与首次引导。
pub fn draw_capture_scene_full_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    input: &CaptureSceneRenderInput<'_>,
    extras: &SceneRenderExtras<'_>,
    palette: &ThemePalette,
) {
    let w = input.bounds.width().max(1) as f32;
    let h = input.bounds.height().max(1) as f32;
    let has_frozen_source = input.frozen.is_some()
        || crate::capture::live_window::gpu_freeze::has_active_gpu_frozen();
    let opaque_frozen_fast = !input.modeless && !input.is_rec && has_frozen_source;
    if !opaque_frozen_fast {
        unsafe {
            rt.Clear(Some(&D2D1_COLOR_F {
                r: 0.0,
                g: 0.0,
                b: 0.0,
                a: 0.0,
            }));
        }
    }

    let sel_scale = input.sel_monitor.dpi_scale.clamp(1.0, 5.0);
    let dim_a = if input.is_rec { 0.24 } else { 0.50 };

    // 1. 常规冻屏底图 + 中性暗幕：优先走 GPU 预烘焙 `CAPTURE_DIMMED_BITMAP` + 亮图精确贴图（0 全屏 Alpha 混合）
    if !input.modeless {
        let (hole_opt, hole_rad) = if let Some(s) = input.sel {
            let lx = (s.left - input.bounds.left) as f32;
            let ty = (s.top - input.bounds.top) as f32;
            let rx = (s.right - input.bounds.left) as f32;
            let by = (s.bottom - input.bounds.top) as f32;
            let sel_local_f = RectF::new(lx, ty, rx, by);
            let hole_rect = if input.beauty_shell.enabled && !input.is_rec {
                compute_beauty_shell_outer_rect(sel_local_f, input.beauty_shell, sel_scale)
            } else {
                sel_local_f
            };
            let hr = if !input.is_rec && !input.beauty_shell.enabled && input.corner_radius > 0.5 {
                (input.corner_radius * sel_scale)
                    .clamp(0.0, hole_rect.width().min(hole_rect.height()) * 0.48)
            } else {
                0.0
            };
            (Some(hole_rect), hr)
        } else if let Some(sr_f) = extras
            .smoothed_snap_rect
            .or_else(|| input.snap_rect.map(|r| r.to_rect_f()))
            && !input.dragging_sel
        {
            let hole = RectF::new(
                sr_f.left - input.bounds.left as f32,
                sr_f.top - input.bounds.top as f32,
                sr_f.right - input.bounds.left as f32,
                sr_f.bottom - input.bounds.top as f32,
            );
            (Some(hole), 0.0)
        } else {
            (None, 0.0)
        };

        let drew_prebaked = has_frozen_source
            && draw_cached_dimmed_backdrop_with_hole_opt_d2d(
                gfx,
                rt,
                input.frozen,
                w,
                h,
                hole_opt,
                hole_rad,
                dim_a,
                extras.clip_rect_local,
            );

        if !drew_prebaked {
            if has_frozen_source {
                draw_cached_frozen_canvas_opt_d2d(rt, input.frozen, RectF::new(0.0, 0.0, w, h));
            }
            if let Ok(dim_br) = unsafe {
                rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, dim_a)), None)
            } {
                if let Some(hole) = hole_opt {
                    draw_dim_with_hole_d2d(gfx, rt, w, h, hole, hole_rad, &dim_br);
                } else {
                    unsafe {
                        rt.FillRectangle(&rect_f(0.0, 0.0, w, h), &dim_br);
                    }
                }
            }
        }
    }

    // 2. 悬停元素吸附高亮框（使用弹簧平滑插值坐标，零瞬跳硬闪）
    if input.sel.is_none()
        && !input.dragging_sel
        && let Some(sr_f) = extras
            .smoothed_snap_rect
            .or_else(|| input.snap_rect.map(|r| r.to_rect_f()))
    {
        let r = rect_f(
            sr_f.left - input.bounds.left as f32,
            sr_f.top - input.bounds.top as f32,
            sr_f.right - input.bounds.left as f32,
            sr_f.bottom - input.bounds.top as f32,
        );
        let snap_col = if input.is_rec {
            CaptureHudPalette::RECORD_CORAL_PRIMARY
        } else {
            palette.accent
        };
        if let Ok(halo) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(snap_col.with_alpha(0.28)), None)
        } && let Ok(br) = unsafe { rt.CreateSolidColorBrush(&color_to_d2d(snap_col), None) }
        {
            let rr = rounded_rect(r, 4.0);
            unsafe {
                rt.DrawRoundedRectangle(&rr, &halo, 5.0, None);
                rt.DrawRoundedRectangle(&rr, &br, 2.0, None);
            }
        }
    }

    // 3. 已锁定选区：非模态底图 + 美壳纯 GPU 外扩（内部先绘翻译与裁剪标注）+ 水印 + 边界/手柄/内角圆角手柄
    if let Some(s) = input.sel {
        let lx = (s.left - input.bounds.left) as f32;
        let ty = (s.top - input.bounds.top) as f32;
        let rx = (s.right - input.bounds.left) as f32;
        let by = (s.bottom - input.bounds.top) as f32;
        let sel_local_f = RectF::new(lx, ty, rx, by);
        let rad = if !input.is_rec && !input.beauty_shell.enabled && input.corner_radius > 0.5 {
            (input.corner_radius * sel_scale).clamp(0.0, (rx - lx).min(by - ty) * 0.48)
        } else {
            0.0
        };

        let scroll_shift_y = if input.modeless && extras.is_long_canvas {
            -(extras.long_canvas_scroll_y.round() as i32)
        } else {
            0
        };
        let editing_text_id = input.inline_text_edit.map(|ie| ie.element_id);
        let shifted_elements: Vec<MarkupElement> = input
            .elements
            .iter()
            .map(|e| {
                let mut copy = e.clone();
                if input.modeless {
                    copy.translate(-s.left, -s.top + scroll_shift_y);
                } else {
                    copy.translate(-input.bounds.left, -input.bounds.top);
                }
                copy
            })
            .collect();
        let visible_elements: Vec<MarkupElement> = shifted_elements
            .iter()
            .filter(|e| Some(e.id) != editing_text_id)
            .cloned()
            .collect();

        // 仅当可见标注中确实包含读取底图像素的滤镜图元（马赛克/模糊/放大镜/智能消除）时，
        // 才按需为非模态长画布或扩画布构建 CPU 采样视图；常规画笔/箭头/图形/文字/序号全程 0 CPU 拷图！
        let needs_modeless_cpu_bg = input.modeless
            && visible_elements.iter().any(|e| {
                matches!(
                    e.tool,
                    MarkupTool::Mosaic
                        | MarkupTool::Blur
                        | MarkupTool::Magnifier
                        | MarkupTool::Inpaint
                )
            });

        let mut checker_preview: Option<ImageBuf> = None;
        let mut long_slice_preview: Option<ImageBuf> = None;
        let mut long_src_rect: Option<RectF> = None;
        if input.modeless
            && let Some(img) = input.frozen
        {
            if extras.is_long_canvas {
                let zoom = extras.long_canvas_zoom.clamp(0.25, 4.0);
                let src_h = ((s.height() as f32) / zoom).round().max(1.0) as i32;
                let max_scroll = (img.height() as i32 - src_h).max(0);
                let sy = (extras.long_canvas_scroll_y.round() as i32).clamp(0, max_scroll);
                let src_w = ((s.width() as f32) / zoom).round().clamp(1.0, img.width() as f32) as i32;
                let cw = src_w.min(img.width() as i32);
                let ch = src_h.min((img.height() as i32 - sy).max(1));
                long_src_rect = Some(RectF::from_xywh(0.0, sy as f32, cw as f32, ch as f32));
                if needs_modeless_cpu_bg {
                    let crop_rc = RectI::from_xywh(0, sy, cw, ch);
                    if let Some(sliced) = crop_image_buf(img, crop_rc) {
                        long_slice_preview = Some(sliced);
                    }
                }
            } else {
                let base_rc = input.modeless_base_rect.unwrap_or(s);
                if s != base_rc && needs_modeless_cpu_bg {
                    checker_preview = build_default_checkerboard_preview(
                        img,
                        PointI::new(base_rc.left, base_rc.top),
                        s,
                        palette.is_dark,
                    );
                }
            }
        }

        let (elem_origin, eff_frozen_bg) = if input.modeless {
            (
                (lx, ty),
                long_slice_preview
                    .as_ref()
                    .or(checker_preview.as_ref())
                    .or(input.frozen),
            )
        } else {
            ((0.0, 0.0), input.frozen)
        };

        // 美化外壳纯 GPU 外扩实时预览（常规复用 `CAPTURE_FROZEN_BITMAP`，非模态走 4096px GPU 瓦片缓存 + WRAP 棋盘格！）
        let draw_inner = |target_rt: &ID2D1RenderTarget| {
            if input.modeless
                && let Some(img) = input.frozen
            {
                let img_key = compute_image_buf_cache_key(img);
                let device_epoch = t3k_graphics::SharedGpuContext::global().device_generation();
                if extras.is_long_canvas {
                    let src_rc = long_src_rect.unwrap_or_else(|| {
                        RectF::from_xywh(0.0, 0.0, img.width() as f32, img.height() as f32)
                    });
                    let drew = MODELESS_BASE_BITMAP_CACHE.with(|c| {
                        c.borrow_mut().draw_tiled_image_subrect_cached(
                            target_rt,
                            device_epoch,
                            img_key,
                            img,
                            src_rc,
                            sel_local_f,
                            1.0,
                        )
                    });
                    if !drew && let Some(bg) = long_slice_preview.as_ref() {
                        draw_image_buf_d2d(target_rt, bg, sel_local_f, 1.0);
                    }
                } else {
                    let base_rc = input.modeless_base_rect.unwrap_or(s);
                    if s != base_rc {
                        // 扩画布棋盘格底纹：单 DrawCall GPU WRAP 纹理，彻底消灭每帧 CPU 逐像素重绘
                        let (col_a, col_b) = if palette.is_dark {
                            ([50, 44, 42, 255], [38, 34, 32, 255])
                        } else {
                            ([242, 238, 235, 255], [220, 214, 210, 255])
                        };
                        let cell_px = (12.0 * sel_scale).round().clamp(6.0, 48.0) as u32;
                        unsafe {
                            target_rt.PushAxisAlignedClip(
                                &rect_f_to_d2d(sel_local_f),
                                windows::Win32::Graphics::Direct2D::D2D1_ANTIALIAS_MODE_ALIASED,
                            );
                        }
                        let cb_opt = MODELESS_BASE_BITMAP_CACHE.with(|c| {
                            c.borrow_mut().get_or_create_checkerboard_brush(
                                target_rt,
                                device_epoch,
                                cell_px,
                                col_a,
                                col_b,
                            )
                        });
                        if let Some(cb) = cb_opt {
                            unsafe {
                                cb.SetTransform(&windows_numerics::Matrix3x2::translation(
                                    sel_local_f.left,
                                    sel_local_f.top,
                                ));
                                target_rt.FillRectangle(&rect_f_to_d2d(sel_local_f), &cb);
                            }
                        }
                        let base_dst = RectF::from_xywh(
                            sel_local_f.left + (base_rc.left - s.left) as f32,
                            sel_local_f.top + (base_rc.top - s.top) as f32,
                            base_rc.width().max(1) as f32,
                            base_rc.height().max(1) as f32,
                        );
                        let full_src =
                            RectF::from_xywh(0.0, 0.0, img.width() as f32, img.height() as f32);
                        let _ = MODELESS_BASE_BITMAP_CACHE.with(|c| {
                            c.borrow_mut().draw_tiled_image_subrect_cached(
                                target_rt,
                                device_epoch,
                                img_key,
                                img,
                                full_src,
                                base_dst,
                                1.0,
                            )
                        });
                        unsafe {
                            target_rt.PopAxisAlignedClip();
                        }
                    } else {
                        let full_src =
                            RectF::from_xywh(0.0, 0.0, img.width() as f32, img.height() as f32);
                        let drew = MODELESS_BASE_BITMAP_CACHE.with(|c| {
                            c.borrow_mut().draw_tiled_image_subrect_cached(
                                target_rt,
                                device_epoch,
                                img_key,
                                img,
                                full_src,
                                sel_local_f,
                                1.0,
                            )
                        });
                        if !drew {
                            draw_image_buf_d2d(target_rt, img, sel_local_f, 1.0);
                        }
                    }
                }
            } else if input.beauty_shell.enabled
                && !input.is_rec
                && (input.frozen.is_some()
                    || crate::capture::live_window::gpu_freeze::has_active_gpu_frozen())
            {
                draw_cached_frozen_subrect_opt_d2d(
                    target_rt,
                    input.frozen,
                    sel_local_f,
                    sel_local_f,
                    true,
                );
            }
            let overlay_img = input.translate_session.and_then(|tr_state| match tr_state.mode {
                InPlaceTranslateMode::Source => None,
                InPlaceTranslateMode::Translated => tr_state.rendered_translated.as_ref(),
                InPlaceTranslateMode::Bilingual => tr_state
                    .rendered_bilingual
                    .as_ref()
                    .or(tr_state.rendered_translated.as_ref()),
            });
            if let Some(img) = overlay_img {
                let ov_key = compute_image_buf_cache_key(img) ^ 0x5452_414E_534C_4154;
                let device_epoch = t3k_graphics::SharedGpuContext::global().device_generation();
                let drew = MODELESS_BASE_BITMAP_CACHE.with(|c| {
                    c.borrow_mut().draw_image_cached(
                        target_rt,
                        device_epoch,
                        ov_key,
                        img,
                        sel_local_f,
                        0.0,
                        0,
                        1.0,
                    )
                });
                if !drew {
                    draw_image_buf_d2d(target_rt, img, sel_local_f, 1.0);
                }
            }
            let clip_for_elements = if input.modeless {
                Some(RectF::from_xywh(0.0, 0.0, sel_local_f.width(), sel_local_f.height()))
            } else {
                Some(sel_local_f)
            };
            let overlay_in_elem_space =
                overlay_img.map(|img| (img, clip_for_elements.unwrap_or(sel_local_f)));
            draw_markup_elements_clipped_with_overlay_d2d(
                gfx,
                target_rt,
                elem_origin,
                &visible_elements,
                input.selected_element_id,
                eff_frozen_bg,
                overlay_in_elem_space,
                clip_for_elements,
                rad,
            );
        };

        if input.beauty_shell.enabled && !input.is_rec {
            let bg_ref_and_roi = if input.modeless {
                long_slice_preview
                    .as_ref()
                    .or(checker_preview.as_ref())
                    .or(input.frozen)
                    .map(|img| (img, RectI::new(0, 0, img.width() as i32, img.height() as i32)))
            } else {
                input.frozen.map(|fc| {
                    let rel = RectI::new(
                        s.left - input.bounds.left,
                        s.top - input.bounds.top,
                        s.right - input.bounds.left,
                        s.bottom - input.bounds.top,
                    );
                    (fc, rel)
                })
            };
            draw_beauty_shell_gpu_preview_subrect_d2d(
                gfx,
                rt,
                sel_local_f,
                input.beauty_shell,
                sel_scale,
                bg_ref_and_roi,
                dim_a,
                draw_inner,
            );
        } else {
            draw_inner(rt);
        }

        // 内联文本编辑器（480ms 节拍光标闪烁）
        if let Some(inline) = input.inline_text_edit
            && let Some(elem) = shifted_elements.iter().find(|e| e.id == inline.element_id)
        {
            let blink_on = ((now_epoch_ms().saturating_sub(inline.blink_start_ms) / 480) % 2) == 0;
            draw_active_inline_text_editor_d2d(
                gfx,
                rt,
                elem_origin,
                elem,
                inline.caret_pos,
                inline.sel_range,
                blink_on,
            );
        }

        // 文字无痕替换叠层预览
        if let Some(tr_rep) = input.text_replace_session {
            let origin_offset = (-(input.bounds.left as f32), -(input.bounds.top as f32));
            let blink_on = (now_epoch_ms() / 480).is_multiple_of(2);
            draw_text_replace_overlay_d2d(
                gfx,
                rt,
                origin_offset,
                tr_rep,
                tr_rep.draft_text.chars().count(),
                blink_on,
            );
        }

        // 水印实时预览
        if input.watermark_enabled && !input.is_rec {
            draw_watermark_preview_d2d(
                gfx,
                rt,
                sel_local_f,
                input.watermark_config,
                input.watermark_context,
            );
        }

        // 独立长画布右侧滚卷指示轨
        if input.modeless
            && extras.is_long_canvas
            && let Some(img) = input.frozen
            && (img.height() as i32) > s.height()
        {
            draw_long_canvas_scrollbar_d2d(
                rt,
                sel_local_f,
                img.height() as f32,
                s.height() as f32,
                extras.long_canvas_scroll_y,
                sel_scale,
                palette,
            );
        }

        // 双层微晶选区边界线 + 8 向控制柄 + Figma 内角圆角手柄
        draw_selection_chrome_and_handles_d2d(
            rt,
            sel_local_f,
            rad,
            sel_scale,
            input,
            extras,
            palette,
        );

        // D-05：旋转拖拽实时角度微晶气泡
        if let Some((rot_eid, snap)) = extras.rotating_snap
            && let Some(rot_elem) = shifted_elements.iter().find(|e| e.id == rot_eid)
        {
            draw_rotation_angle_bubble_d2d(
                gfx,
                rt,
                rot_elem,
                snap,
                sel_scale,
                h.round() as i32,
            );
        }

        // D-09 / D-15：选区内空心双环笔刷光标（橡皮擦 / 自由涂抹）与半透明幽灵序号跟随预览
        let cur_f = t3k_graphics::PointF::new(input.cursor_pos.0 as f32, input.cursor_pos.1 as f32);
        let on_toolbar_chrome = (input.primary_toolbar_rect.is_valid()
            && input.primary_toolbar_rect.contains_point(cur_f))
            || (input.secondary_toolbar_rect.is_valid()
                && input.secondary_toolbar_rect.contains_point(cur_f));
        let cur_local = (
            (input.cursor_pos.0 - input.bounds.left) as f32,
            (input.cursor_pos.1 - input.bounds.top) as f32,
        );
        let in_sel_local = cur_local.0 >= sel_local_f.left
            && cur_local.0 <= sel_local_f.right
            && cur_local.1 >= sel_local_f.top
            && cur_local.1 <= sel_local_f.bottom;
        if !input.is_rec && !input.dragging_sel && !extras.has_open_popup && !on_toolbar_chrome && in_sel_local {
            match extras.active_tool {
                Some(MarkupTool::Eraser) => {
                    let r_px = (extras.prefs.eraser_radius.clamp(6, 64) as f32) * sel_scale;
                    draw_brush_cursor_circle_d2d(rt, cur_local, r_px, sel_scale);
                }
                Some(MarkupTool::Mosaic | MarkupTool::Blur | MarkupTool::Inpaint)
                    if extras.prefs.effect_freehand_mode =>
                {
                    let r_px = (extras.prefs.effect_brush_width.clamp(8, 64) as f32 * 0.5) * sel_scale;
                    draw_brush_cursor_circle_d2d(rt, cur_local, r_px, sel_scale);
                }
                Some(MarkupTool::Number)
                    if !extras.is_busy_interacting
                        && input.inline_text_edit.is_none()
                        && input.hovered_handle == HitArea::Body =>
                {
                    let hit_r = (8.0 * sel_scale).round() as i32;
                    let over_existing = hit_test_elements_with_context(
                        input.elements,
                        PointI::new(input.cursor_pos.0, input.cursor_pos.1),
                        hit_r,
                        input.selected_element_id,
                        None,
                        input.bounds.height(),
                    )
                    .is_some();
                    if !over_existing {
                        draw_number_ghost_cursor_d2d(
                            gfx,
                            rt,
                            cur_local,
                            sel_scale,
                            extras.prefs,
                            extras.next_number_value,
                            sel_local_f,
                        );
                    }
                }
                _ => {}
            }
        }
    }

    // 4. 历史活画布顶部微晶状态条（无 Shift `/` 进入，`,` / `.` 翻页）
    if extras.history_recall_active && extras.history_total > 0 {
        draw_history_recall_banner_d2d(
            gfx,
            rt,
            input,
            extras.history_recall_index,
            extras.history_total,
            palette,
        );
    }

    // 5. 首次截图微晶引导胶囊（仅在常规截屏 Selecting 态展示，点按钮或「知道了」持久化收起）
    if !input.modeless
        && !input.is_rec
        && extras.lifecycle == OverlayLifecycleState::Selecting
        && !input.dragging_sel
        && let Some((guide_st, labels, gran, after_act)) = extras.first_run_guide
    {
        let origin_offset = (-(input.bounds.left as f32), -(input.bounds.top as f32));
        draw_capture_first_run_guide_d2d(
            gfx,
            rt,
            origin_offset,
            guide_st,
            labels,
            gran,
            after_act,
            input.cursor_monitor.dpi_scale.clamp(1.0, 5.0),
            palette,
            extras.floating_style,
            extras.material,
            extras.backdrop,
            extras.caps.transparency_enabled,
            extras.caps.is_software_adapter,
        );
    }
}

fn draw_dim_with_hole_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    w: f32,
    h: f32,
    hole: RectF,
    hole_rad: f32,
    dim_br: &windows::Win32::Graphics::Direct2D::ID2D1SolidColorBrush,
) {
    let lx = hole.left.clamp(0.0, w);
    let ty = hole.top.clamp(0.0, h);
    let rx = hole.right.clamp(0.0, w);
    let by = hole.bottom.clamp(0.0, h);

    if hole_rad > 0.5
        && let Ok(hole_geo) = unsafe {
            gfx.d2d_factory
                .CreateRoundedRectangleGeometry(&rounded_rect(rect_f(lx, ty, rx, by), hole_rad))
        }
        && let Ok(full_geo) = unsafe {
            gfx.d2d_factory
                .CreateRectangleGeometry(&rect_f(0.0, 0.0, w, h))
        }
        && let Ok(path) = unsafe { gfx.d2d_factory.CreatePathGeometry() }
        && let Ok(sink) = unsafe { path.Open() }
    {
        let ok = unsafe {
            full_geo
                .CombineWithGeometry(
                    &hole_geo,
                    D2D1_COMBINE_MODE_EXCLUDE,
                    None,
                    0.25,
                    &sink,
                )
                .is_ok()
                && sink.Close().is_ok()
        };
        if ok {
            unsafe {
                rt.FillGeometry(&path, dim_br, None);
            }
            return;
        }
    }
    unsafe {
        rt.FillRectangle(&rect_f(0.0, 0.0, w, ty), dim_br);
        rt.FillRectangle(&rect_f(0.0, by, w, h), dim_br);
        rt.FillRectangle(&rect_f(0.0, ty, lx, by), dim_br);
        rt.FillRectangle(&rect_f(rx, ty, w, by), dim_br);
    }
}

fn draw_selection_chrome_and_handles_d2d(
    rt: &ID2D1RenderTarget,
    sel_local_f: RectF,
    rad: f32,
    sel_scale: f32,
    input: &CaptureSceneRenderInput<'_>,
    extras: &SceneRenderExtras<'_>,
    palette: &ThemePalette,
) {
    let lx = sel_local_f.left;
    let ty = sel_local_f.top;
    let rx = sel_local_f.right;
    let by = sel_local_f.bottom;
    let box_rc = rect_f(lx, ty, rx, by);

    if input.is_rec {
        if let Ok(br) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::RECORD_CORAL_PRIMARY), None)
        } {
            unsafe {
                rt.DrawRoundedRectangle(&rounded_rect(box_rc, rad), &br, 2.2, None);
            }
        }
    } else {
        if let Ok(halo) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(CaptureHudPalette::SELECTION_SOFT_HALO), None)
        } {
            unsafe {
                rt.DrawRoundedRectangle(
                    &rounded_rect(rect_f(lx - 1.5, ty - 1.5, rx + 1.5, by + 1.5), rad + 1.5),
                    &halo,
                    3.0,
                    None,
                );
            }
        }
        if let Ok(outer) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(palette.accent), None)
        } {
            unsafe {
                rt.DrawRoundedRectangle(&rounded_rect(box_rc, rad), &outer, 1.8, None);
            }
        }
        if let Ok(inner) = unsafe {
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.85)), None)
        } {
            unsafe {
                rt.DrawRoundedRectangle(
                    &rounded_rect(rect_f(lx + 1.0, ty + 1.0, rx - 1.0, by - 1.0), (rad - 1.0).max(0.0)),
                    &inner,
                    0.9,
                    None,
                );
            }
        }
    }

    // 8 向手柄（选区锁定态且非拉框时呈现）
    if !input.dragging_sel {
        let mx = (lx + rx) * 0.5;
        let my = (ty + by) * 0.5;
        let handles: [(HitArea, f32, f32); 8] = [
            (HitArea::LT, lx, ty),
            (HitArea::T, mx, ty),
            (HitArea::RT, rx, ty),
            (HitArea::R, rx, my),
            (HitArea::RB, rx, by),
            (HitArea::B, mx, by),
            (HitArea::LB, lx, by),
            (HitArea::L, lx, my),
        ];
        let base_r = 4.2 * sel_scale;
        let accent = if input.is_rec {
            CaptureHudPalette::RECORD_CORAL_PRIMARY
        } else {
            palette.accent
        };
        if let (Ok(fill_br), Ok(stroke_br), Ok(hot_br)) = unsafe {
            (
                rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.98)), None),
                rt.CreateSolidColorBrush(&color_to_d2d(accent), None),
                rt.CreateSolidColorBrush(&color_to_d2d(accent.with_alpha(0.32)), None),
            )
        } {
            for (area, hx, hy) in handles {
                let hovered = input.hovered_handle == area;
                let r = if hovered { base_r * 1.25 } else { base_r };
                if hovered {
                    unsafe {
                        rt.FillEllipse(
                            &D2D1_ELLIPSE {
                                point: Vector2 { x: hx, y: hy },
                                radiusX: r + 3.0 * sel_scale,
                                radiusY: r + 3.0 * sel_scale,
                            },
                            &hot_br,
                        );
                    }
                }
                let ell = D2D1_ELLIPSE {
                    point: Vector2 { x: hx, y: hy },
                    radiusX: r,
                    radiusY: r,
                };
                unsafe {
                    rt.FillEllipse(&ell, &fill_br);
                    rt.DrawEllipse(&ell, &stroke_br, 1.6 * sel_scale, None);
                }
            }
        }

        // Figma 内角圆角拖拽手柄（仅在无标注工具激活、非录屏且选区足够大时按 SSOT 公式绘制）
        if !input.is_rec
            && !input.is_markup_active
            && !input.modeless
            && CornerRadiusHelper::can_show_handles(
                sel_local_f.width(),
                sel_local_f.height(),
                sel_scale,
                48.0,
            )
        {
            let eff_radius_px = if input.beauty_shell.enabled {
                input.beauty_shell.corner_radius * sel_scale
            } else {
                input.corner_radius * sel_scale
            };
            let corners = CornerRadiusHelper::corner_handles_for_pixel_radius(
                lx,
                ty,
                rx,
                by,
                eff_radius_px,
                sel_scale,
                false,
            );
            let cur_local_x = (input.cursor_pos.0 - input.bounds.left) as f32;
            let cur_local_y = (input.cursor_pos.1 - input.bounds.top) as f32;
            let prox = CornerRadiusHelper::evaluate_proximity(
                &corners,
                cur_local_x,
                cur_local_y,
                sel_scale,
                extras.corner_radius_dragging,
                extras.corner_radius_hovered_idx,
                cur_local_x,
                cur_local_y,
            );
            let show_alpha = if extras.corner_radius_dragging {
                1.0
            } else if eff_radius_px > 0.5 {
                prox.visibility_alpha.max(0.55)
            } else {
                prox.visibility_alpha
            };
            if show_alpha > 0.04
                && let (Ok(fill_br), Ok(ring_br)) = unsafe {
                    (
                        rt.CreateSolidColorBrush(
                            &color_to_d2d(ColorF::rgba(1.0, 1.0, 1.0, 0.94 * show_alpha)),
                            None,
                        ),
                        rt.CreateSolidColorBrush(
                            &color_to_d2d(palette.accent.with_alpha(0.95 * show_alpha)),
                            None,
                        ),
                    )
                }
            {
                for (i, ch) in corners.iter().enumerate() {
                    let hot = extras.corner_radius_hovered_idx == Some(i)
                        || (extras.corner_radius_dragging && i == 0);
                    let r = (if hot { 5.2 } else { 4.2 }) * sel_scale;
                    let ell = D2D1_ELLIPSE {
                        point: Vector2 { x: ch.x, y: ch.y },
                        radiusX: r,
                        radiusY: r,
                    };
                    unsafe {
                        rt.FillEllipse(&ell, &fill_br);
                        rt.DrawEllipse(&ell, &ring_br, 1.6 * sel_scale, None);
                    }
                }
            }
        }
    }
}

fn draw_long_canvas_scrollbar_d2d(
    rt: &ID2D1RenderTarget,
    sel_local_f: RectF,
    content_h: f32,
    viewport_h: f32,
    scroll_y: f32,
    scale: f32,
    palette: &ThemePalette,
) {
    if content_h <= viewport_h + 1.0 {
        return;
    }
    let track_w = 5.0 * scale;
    let margin = 6.0 * scale;
    let track_h = (sel_local_f.height() - margin * 2.0).max(24.0);
    let track_x = sel_local_f.right - track_w - margin;
    let track_y = sel_local_f.top + margin;
    let thumb_h = ((viewport_h / content_h) * track_h).clamp(24.0 * scale, track_h);
    let max_scroll = (content_h - viewport_h).max(1.0);
    let ratio = (scroll_y / max_scroll).clamp(0.0, 1.0);
    let thumb_y = track_y + ratio * (track_h - thumb_h);

    if let (Ok(track_br), Ok(thumb_br)) = unsafe {
        (
            rt.CreateSolidColorBrush(&color_to_d2d(ColorF::rgba(0.0, 0.0, 0.0, 0.24)), None),
            rt.CreateSolidColorBrush(&color_to_d2d(palette.accent.with_alpha(0.82)), None),
        )
    } {
        unsafe {
            rt.FillRoundedRectangle(
                &rounded_rect(rect_f(track_x, track_y, track_x + track_w, track_y + track_h), track_w * 0.5),
                &track_br,
            );
            rt.FillRoundedRectangle(
                &rounded_rect(rect_f(track_x, thumb_y, track_x + track_w, thumb_y + thumb_h), track_w * 0.5),
                &thumb_br,
            );
        }
    }
}

fn draw_history_recall_banner_d2d(
    gfx: &SharedGraphics,
    rt: &ID2D1RenderTarget,
    input: &CaptureSceneRenderInput<'_>,
    idx: usize,
    total: usize,
    palette: &ThemePalette,
) {
    let mon = input.sel_monitor;
    let s = mon.dpi_scale.clamp(1.0, 5.0);
    let i18n = OverlayI18n::global();
    let label = format!(
        "{} {}/{}  |  , / . {}  |  / {}",
        i18n.tr("历史截图", "History"),
        idx + 1,
        total,
        i18n.tr("翻页", "Browse"),
        i18n.tr("返回实时", "Exit"),
    );
    let pill_w = 290.0 * s;
    let pill_h = 30.0 * s;
    let cx = (mon.bounds.left + mon.bounds.right) * 0.5 - input.bounds.left as f32;
    let top = mon.bounds.top - input.bounds.top as f32 + 14.0 * s;
    let rc = RectF::from_xywh(cx - pill_w * 0.5, top, pill_w, pill_h);
    if let (Ok(bg), Ok(bd)) = unsafe {
        (
            rt.CreateSolidColorBrush(&color_to_d2d(palette.panel_bg.with_alpha(0.92)), None),
            rt.CreateSolidColorBrush(&color_to_d2d(palette.accent.with_alpha(0.75)), None),
        )
    } {
        let rr = rounded_rect(rect_f_to_d2d(rc), pill_h * 0.5);
        unsafe {
            rt.FillRoundedRectangle(&rr, &bg);
            rt.DrawRoundedRectangle(&rr, &bd, 1.2 * s, None);
        }
    }
    draw_themed_text_with_options_d2d(
        gfx,
        rt,
        &label,
        rc,
        palette.primary_text,
        (12.2 * s).max(11.8),
        TextWeight::SemiBold,
        TextAlign::Center,
        TextParaAlign::Center,
        &TextDrawOptions {
            respect_text_scale: false,
            wrap: false,
            ellipsis: true,
            ..Default::default()
        },
    );
}
