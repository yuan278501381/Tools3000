//! `t3k-capture-markup` — Tools3000 纯 Rust 2024 截图矢量标注引擎（100% 零 OpenCV）。
//!
//! 涵盖能力：
//! - 完整标注图元模型与 Undo/Redo 命令栈 + `#551` 独立工具填充偏好槽位；
//! - 基于 `tiny-skia` 与 `t3k-graphics::image_buf` 的抗锯齿矢量与马赛克/高斯模糊光栅化；
//! - 纯 Rust 2D 最小二乘渐变平面拟合 + FMM (Fast Marching Method) 金字塔 Telea 智能消除与
//!   `InpaintWorkerClient` (`Tools3000_MediaWorker.exe --worker=inpaint`) 桥接；
//! - `#464` 标准化 BGRA 像素 SHA-256 非破坏性矢量 Sidecar 存储（有界 LRU 100 / 120 MiB、
//!   隐私开关 0 落盘与 `ClipboardImagesDeletedEvent` 联动物理抹除）；
//! - `#464` 非模态透明外扩画布几何、拖拽期 `HRGN` 穿透策略与黑/白双底真透明 BGRA Alpha 反解；
//! - 单一水印导出事实源 `WatermarkRenderer`、4 形态美化套壳 `BeautyShell`、
//!   原位文字替换 `TextReplaceEngine`、原位翻译排版防火墙与 `FeatureModule` RPC 注册。

#[cfg(feature = "windows-pal")]
pub mod arrows;
#[cfg(feature = "windows-pal")]
pub mod beauty_shell;
pub mod constants;
#[cfg(feature = "windows-pal")]
pub mod curved_text;
#[cfg(feature = "windows-pal")]
pub mod eraser;
#[cfg(feature = "windows-pal")]
pub mod expand_canvas;
#[cfg(feature = "windows-pal")]
pub mod geometry;
#[cfg(feature = "windows-pal")]
pub mod handle_drag;
#[cfg(feature = "windows-pal")]
pub mod hit_test;
#[cfg(feature = "windows-pal")]
pub mod in_place_translate;
#[cfg(feature = "windows-pal")]
pub mod inpaint;
#[cfg(feature = "windows-pal")]
pub mod magnifier;
#[cfg(feature = "windows-pal")]
pub mod number_badge;
#[cfg(any(feature = "client", feature = "windows-pal"))]
pub mod preferences;
#[cfg(feature = "windows-pal")]
pub mod preview_bridge;
#[cfg(feature = "windows-pal")]
pub mod rasterizer;
#[cfg(any(feature = "client", feature = "windows-pal"))]
pub mod sidecar;
#[cfg(feature = "windows-pal")]
pub mod text_raster;
#[cfg(feature = "windows-pal")]
pub mod text_replace;
pub mod toolbar_state;
#[cfg(any(feature = "client", feature = "windows-pal"))]
pub mod tool_profiles;
#[cfg(any(feature = "client", feature = "windows-pal"))]
pub mod types;
#[cfg(feature = "windows-pal")]
pub mod watermark;

#[cfg(feature = "windows-pal")]
pub use beauty_shell::{
    BEAUTY_TORN_ALL, BEAUTY_TORN_BOTTOM, BEAUTY_TORN_LEFT, BEAUTY_TORN_NONE, BEAUTY_TORN_RIGHT,
    BEAUTY_TORN_TOP, BeautyBackgroundType, BeautyMacTheme, BeautyPaletteSpec, BeautyShell,
    BeautyShellOptions, BeautyShellStyle, BeautyTornGeometrySpec, apply_rounded_corners,
    evaluate_beauty_torn_depth, normalize_beauty_torn_edges_mask, resolve_beauty_palette_rgb,
    resolve_concentric_radii, resolve_effective_beauty_padding, resolve_macos_shadow_margins,
    resolve_minimal_frame_margins, resolve_torn_edge_spec, sample_perimeter_luma,
    sample_perimeter_luma_in_rect, sample_top_edge_bgr_and_dark,
    sample_top_edge_bgr_and_dark_in_rect,
};
pub use constants::{
    BEAUTY_PADDING_AUTO, BEAUTY_PADDING_SLIDER_MAX, BEAUTY_PADDING_SLIDER_MIN,
    CONFIG_MARKUP_TOOL_PROFILES_ROOT, FREEHAND_DEFAULT_MIN_STEP_SQ,
    MAGNIFIER_CALLOUT_OFFSET_THRESHOLD_PX, MAGNIFIER_MAX_RADIUS, MAGNIFIER_MAX_SCALE,
    MAGNIFIER_MIN_RADIUS, MAGNIFIER_MIN_SCALE, MAGNIFIER_WHEEL_STEP, MARKUP_PREFS_SCHEMA_VERSION,
    ROTATION_SNAP_CARDINAL_STEP_DEG, ROTATION_SNAP_CARDINAL_TOL_DEG, ROTATION_SNAP_IMAGE_TOL_DEG,
    ROTATION_SNAP_SHIFT_STEP_DEG,
};
#[cfg(feature = "windows-pal")]
pub use curved_text::{
    CurvedGlyphPlacement, CurvedPathLut, CurvedPathSample, build_curved_path_lut,
    build_default_curved_text_points, compute_curved_text_bounds, layout_curved_glyphs,
    resolve_curved_text_control_points, resolve_curved_text_points_i,
};
#[cfg(feature = "windows-pal")]
pub use eraser::erase_elements_at_point;
#[cfg(feature = "windows-pal")]
pub use expand_canvas::{
    CheckerPalette, ExpandedCanvasPlacement, ExpandedCompositionOutput, ModelessInteractionFlags,
    ModelessOverlayLayoutSnapshot, SelectionHandle, adjust_modeless_selection_expandable,
    build_checkerboard_preview_base, build_default_checkerboard_preview,
    build_expanded_clean_base_bgra, collect_modeless_interactive_rects, compose_expanded_output,
    compute_expanded_canvas_placement, image_has_transparency, recover_true_alpha_pixel,
    resolve_checker_palette, should_relax_modeless_hit_region,
};
#[cfg(feature = "windows-pal")]
pub use geometry::{
    AdaptiveDashResult, CapTrimMetrics, DashBaseMetrics, RotateHandleGeometry,
    build_ellipse_float_contour, build_line_or_curve_path, build_rounded_rect_float_contour,
    compute_anchored_rotated_resize, compute_base_dash_metrics, compute_cap_trim_metrics,
    compute_loupe_boundary_distance, compute_rotate_handle_geometry,
    compute_smart_magnifier_callout_center, compute_world_aabb, generate_catmull_rom_spline,
    local_to_world_2d, needs_catmull_rom_smoothing, normalize_angle_deg,
    resolve_effective_line_caps, rotate_vec_2d, rotated_corners_f,
    solve_closed_smooth_adaptive_dash, solve_open_adaptive_dash, solve_phase_locked_wavy_polyline,
    solve_rect_adaptive_dash, trim_polyline_ends, world_to_local_2d,
};
#[cfg(feature = "windows-pal")]
pub use handle_drag::{
    ElementDragOptions, RotationSnapResult, append_freehand_sample_point, apply_corner_radius_drag,
    apply_element_drag_handle, apply_element_drag_handle_with_options, apply_element_rotation_drag,
    apply_magnifier_drag_clamped, reset_element_rotation, reset_text_box_auto_size,
    resolve_snapped_rotation_angle, toggle_element_corner_radius,
};
#[cfg(feature = "windows-pal")]
pub use hit_test::{
    CornerRadiusHandlePoint, HitTestContext, MarkupHitResult, can_show_corner_radius_handles,
    compute_arrow_or_line_curve_handle, compute_corner_radius_handles,
    compute_magnifier_focus_handle_pt, compute_number_badge_half_extents,
    compute_number_scale_handle_pt, compute_text_move_grip_rect, element_selection_box,
    hit_test_corner_radius_handles, hit_test_element, hit_test_element_with_context,
    hit_test_elements, hit_test_elements_with_context, hit_test_elements_with_selection,
    is_endpoint_handle_tool,
};
#[cfg(feature = "windows-pal")]
pub use in_place_translate::{
    InPlaceTranslateLayoutConstraints, InPlaceTranslateLayoutResult, StructuredLineHeadKind,
    StructuredLineTailKind, classify_structured_line_head, classify_structured_line_tail,
    is_hex_commit_hash_core, looks_like_code_or_tech_token, looks_like_identifier_or_serial_code,
    looks_like_sql_statement_or_clause, looks_like_url_or_file_path, should_skip_translation,
    solve_in_place_translate_layout,
};
#[cfg(feature = "windows-pal")]
pub use inpaint::{
    InpaintBackgroundAnalysis, InpaintQualityTier, InpaintSceneKind, InpaintWorkerClient,
    InpaintWorkerRequest, InpaintWorkerResponse, InpaintWorkerTransport,
    MediaWorkerSubprocessTransport, analyze_inpaint_background, apply_inpaint_element_to_canvas,
    blend_inpaint_result_feathered, calibrate_ai_color_shift, compute_inpaint_context_padding,
    fmm_telea_inpaint_bgra, inpaint_region_auto, render_clean_plane_inpaint,
    render_fast_pyramid_telea, validate_ai_inpaint_quality,
};
#[cfg(feature = "windows-pal")]
pub use magnifier::{render_magnifier_element, sample_and_upscale_lanczos4_replicate};
#[cfg(feature = "windows-pal")]
pub use number_badge::{
    NUMBER_BADGE_BASE_RADIUS_PX, NUMBER_BADGE_MAX_SCALE, NUMBER_BADGE_MIN_SCALE,
    NUMBER_BADGE_SIZE_PRESETS, NUMBER_GHOST_CURSOR_OPACITY, NumberBadgeRenderStyle,
    NumberBadgeVisualSpec, compute_badge_color_luminance, resolve_number_badge_render_style,
    resolve_number_badge_typography, resolve_number_badge_visual_spec,
    resolve_number_hollow_stroke_width, resolve_number_size_scale, step_number_size_scale,
};
#[cfg(any(feature = "client", feature = "windows-pal"))]
pub use preferences::{
    MarkupPreferences, ToolFamilyProfile, ToolFillStyleProfile, is_global_watermark_enabled,
    set_global_watermark_enabled,
};
#[cfg(any(feature = "client", feature = "windows-pal"))]
pub use tool_profiles::{ToolProfileKey, ToolProfileTable, ToolStyleProfile};
#[cfg(feature = "windows-pal")]
pub use preview_bridge::{
    LineCapGeometry, MagnifierCalloutPlan, build_line_cap_geometry, build_magnifier_callout_plan,
    build_torn_edge_contour_points, compute_effect_roi, crop_bgra_border_replicate, crop_bgra_roi,
    hash_element_roi_key, paste_bgra_roi, resolve_arrow_outline_color,
};
#[cfg(feature = "windows-pal")]
pub use rasterizer::{
    CubicRibbonArrowMesh, MarkupRasterizer, SweepFadeArrowMesh, TaperedArrowMesh,
    apply_blur_effect, apply_mosaic_effect, build_cubic_ribbon_arrow_mesh, build_ellipse_path,
    build_rounded_rect_path, build_sweep_fade_arrow_mesh, build_tapered_arrow_mesh,
    compute_adaptive_text_outline_color, eval_cubic_bezier_frame, eval_curved_text_points,
    eval_wavy_points, image_buf_to_pixmap, pixmap_to_image_buf, resolve_cubic_ribbon_points,
    resolve_sweep_fade_points, sample_region_luminance,
};
#[cfg(any(feature = "client", feature = "windows-pal"))]
pub use sidecar::{
    MarkupSidecarStore, ReannotateClipboardPolicy, RestoredSidecarPin, Sha256Hasher,
    SidecarDocument, SidecarSaveResult, SidecarStorageStats, compute_image_pixel_hash_hex,
    decode_png_bytes_to_bgra, encode_image_png_bytes, encode_image_png_default, sha256_hex,
};
#[cfg(feature = "windows-pal")]
pub use text_raster::{
    TextLayoutMetrics, TextRasterStyle, clear_text_raster_tls_cache,
    draw_centered_text_onto_canvas, draw_text_onto_canvas, measure_char_advances,
    measure_text_layout, rasterize_text_alpha_tile,
};
#[cfg(feature = "windows-pal")]
pub use text_replace::{
    ExtractedTextStyle, LinearBgPlane, TextReplaceEditOverlayMetrics, TextReplaceEngine,
    TextReplaceRenderSpec,
};
#[cfg(any(feature = "client", feature = "windows-pal"))]
pub use toolbar_state::CaptureMarkupModule;
pub use toolbar_state::{
    ActiveCapturePopup, AspectRatioPopupState, CaptureToolbarState, DropdownMenuPopupState,
    DropdownType, PopupRect, QrResultPopupState, SizeMenuPopupState, SliderPopupState,
    SliderPopupType, StylePopoverPopupState, StylePopoverType, SubmenuKind, SubmenuPopupState,
    ToolbarCustomizerPopupState,
};
#[cfg(any(feature = "client", feature = "windows-pal"))]
pub use types::{
    ArrowStyle, LineCapStyle, LineStyle, MagnifierCalloutStyle, MarkupColor, MarkupCommand,
    MarkupDocument, MarkupElement, MarkupTool, MarkupToolFamily, NumberBadgeShape, NumberFormat,
    PointI, QUICK_PALETTE_COLORS, TextAlign, TextColorTarget, TextMarkupMode, TextReplaceBgMode,
    TextReplaceFontClass, is_freehand_path_element, should_auto_select_after_commit,
};
#[cfg(feature = "windows-pal")]
pub use watermark::{
    ExportWatermarkArtifact, WatermarkAnchor, WatermarkConfig, WatermarkContext, WatermarkMode,
    WatermarkRenderer,
};

#[cfg(all(test, feature = "windows-pal"))]
mod tests {
    use std::path::PathBuf;
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::Arc;
    use std::time::{SystemTime, UNIX_EPOCH};

    use serde_json::json;
    use t3k_clipboard::ClipboardImagesDeletedEvent;
    use t3k_config::ConfigStore;
    use t3k_extension_sdk::{FaultDomain, ModuleRegistry, RpcRequest};
    use t3k_graphics::{ImageBuf, PixelFormat, RectF, RectI};
    use t3k_system::events::EventBus;

    use super::*;

    fn unique_temp_dir(tag: &str) -> PathBuf {
        static SEQ: AtomicUsize = AtomicUsize::new(1);
        let n = SEQ.fetch_add(1, Ordering::Relaxed);
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap_or_default()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("t3k_markup_test_{tag}_{ts}_{n}"));
        std::fs::create_dir_all(&dir).unwrap();
        dir
    }

    fn make_gradient_bgra(w: u32, h: u32) -> ImageBuf {
        let mut img = ImageBuf::new_zeroed(w, h, PixelFormat::Bgra8Straight).unwrap();
        for y in 0..h {
            let row = img.row_mut(y);
            for x in 0..w {
                let o = (x as usize) * 4;
                row[o] = (40 + (x * 160 / w.max(1))) as u8;
                row[o + 1] = (60 + (y * 140 / h.max(1))) as u8;
                row[o + 2] = (200 - (x * 80 / w.max(1))) as u8;
                row[o + 3] = 255;
            }
        }
        img
    }

    #[test]
    fn issue_551_independent_tool_fill_style_slots_and_legacy_compat() {
        let cfg = ConfigStore::new();
        let mut prefs = MarkupPreferences::load_from_config(&cfg);

        // 默认契约：Rectangle / Ellipse 空心 (false)，Number 实心 (true)
        assert!(!prefs.rectangle_fill_style.fill_mode);
        assert!(!prefs.ellipse_fill_style.fill_mode);
        assert!(prefs.number_fill_style.fill_mode);

        // 切至 Number -> 保持实心；切至 Rectangle -> 保持空心；切至 Ellipse 开启实心 -> 绝不污染 Rectangle/Number
        prefs.select_tool(MarkupTool::Number);
        assert!(prefs.current_fill_mode);
        prefs.select_tool(MarkupTool::Rectangle);
        assert!(!prefs.current_fill_mode);
        prefs.select_tool(MarkupTool::Ellipse);
        assert!(!prefs.current_fill_mode);
        prefs.set_current_shape_fill_style(true, false, MarkupColor::BLUE);
        assert!(prefs.ellipse_fill_style.fill_mode);
        assert!(!prefs.ellipse_fill_style.shape_border_enabled);

        // 切回 Rectangle：绝不被同属 ShapeLine 族的 Ellipse 串台
        prefs.select_tool(MarkupTool::Rectangle);
        assert!(!prefs.current_fill_mode);
        assert!(prefs.current_shape_border_enabled);

        // 切到 Number 并关闭填充 -> 仅影响 Number
        prefs.select_tool(MarkupTool::Number);
        prefs.set_current_fill_mode(false);
        assert!(!prefs.number_fill_style.fill_mode);
        assert!(prefs.ellipse_fill_style.fill_mode);
        assert!(!prefs.rectangle_fill_style.fill_mode);

        // 持久化至 /capture/markup/toolStyles/{rectangle,ellipse,number} 后重载 100% 保持独立
        prefs.save_to_config(&cfg).unwrap();
        assert!(!cfg.get_or("/capture/markup/toolStyles/rectangle/fillMode", true));
        assert!(cfg.get_or("/capture/markup/toolStyles/ellipse/fillMode", false));
        assert!(!cfg.get_or("/capture/markup/toolStyles/number/fillMode", true));

        let reloaded = MarkupPreferences::load_from_config(&cfg);
        assert!(!reloaded.rectangle_fill_style.fill_mode);
        assert!(reloaded.ellipse_fill_style.fill_mode);
        assert!(!reloaded.ellipse_fill_style.shape_border_enabled);
        assert!(!reloaded.number_fill_style.fill_mode);

        // 向下兼容旧版仅有 /capture/markup/fillMode=true 的配置文件（无 toolStyles 新键）
        let legacy_cfg = ConfigStore::from_value(json!({
            "capture": {
                "markup": {
                    "fillMode": false,
                    "shapeBorderEnabled": true,
                    "shapeFillColor": "#112233"
                }
            }
        }));
        let from_legacy = MarkupPreferences::load_from_config(&legacy_cfg);
        assert!(!from_legacy.rectangle_fill_style.fill_mode);
        assert!(!from_legacy.ellipse_fill_style.fill_mode);
        // 旧版 fillMode=false 绝不能把 Number 默认实心 (true) 冲成空心！
        assert!(from_legacy.number_fill_style.fill_mode);
        assert_eq!(
            from_legacy.rectangle_fill_style.shape_fill_color,
            MarkupColor::rgba(0x11, 0x22, 0x33, 255)
        );
    }

    #[test]
    fn tiny_skia_vector_rasterizer_and_mosaic_blur_effects_work() {
        let base = ImageBuf::filled_bgra(160, 120, PixelFormat::Bgra8Straight, [240, 240, 240, 255])
            .unwrap();

        let mut rect = MarkupElement::new(1, MarkupTool::RoundedRectangle);
        rect.start_pt = PointI::new(10, 10);
        rect.end_pt = PointI::new(60, 50);
        rect.fill = true;
        rect.shape_fill_color = MarkupColor::BLUE;
        rect.color = MarkupColor::RED;

        let mut arrow = MarkupElement::new(2, MarkupTool::CurvedArrow);
        arrow.start_pt = PointI::new(70, 20);
        arrow.end_pt = PointI::new(140, 60);
        arrow.color = MarkupColor::GREEN;
        arrow.thickness = 4.0;

        let mut num = MarkupElement::new(3, MarkupTool::Number);
        num.start_pt = PointI::new(30, 90);
        num.number_value = 3;
        num.fill = true;
        num.color = MarkupColor::RED;

        let mut text = MarkupElement::new(4, MarkupTool::Text);
        text.start_pt = PointI::new(70, 80);
        text.end_pt = PointI::new(150, 108);
        text.text = "OK 42".to_string();
        text.color = MarkupColor::BLACK;

        let out = MarkupRasterizer::composite(&base, &[rect, arrow, num, text]).unwrap();
        // 验证填充矩形中心已变为蓝色
        let center_px = &out.row(30)[35 * 4..35 * 4 + 4];
        assert_eq!(center_px[2], MarkupColor::BLUE.r);
        assert_eq!(center_px[1], MarkupColor::BLUE.g);
        assert_eq!(center_px[0], MarkupColor::BLUE.b);
        // 验证序号徽章与文字产生了非底色绘制像素
        assert_ne!(out.as_bytes(), base.as_bytes());

        // 马赛克 & 高斯模糊区域隐私打码验证：棋盘高对比图案在打码区方差显著下降，区域外 100% 保持原样
        let mut checker = ImageBuf::new_zeroed(80, 80, PixelFormat::Bgra8Straight).unwrap();
        for y in 0..80u32 {
            let row = checker.row_mut(y);
            for x in 0..80u32 {
                let v = if ((x + y) & 1) == 0 { 250u8 } else { 10u8 };
                let o = (x as usize) * 4;
                row[o..o + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }

        let mut mosaic = MarkupElement::new(5, MarkupTool::Mosaic);
        mosaic.start_pt = PointI::new(10, 10);
        mosaic.end_pt = PointI::new(42, 42);
        mosaic.mosaic_block_size = 8;

        let mut blur = MarkupElement::new(6, MarkupTool::Blur);
        blur.start_pt = PointI::new(48, 48);
        blur.end_pt = PointI::new(74, 74);
        blur.blur_radius = 12.0;

        let masked = MarkupRasterizer::composite(&checker, &[mosaic, blur]).unwrap();
        // 马赛克块 (16..24, 16..24) 内部所有像素均收敛至均值 ~130
        let m_px = masked.row(18)[18 * 4];
        assert!((m_px as i32 - 130).abs() <= 5, "mosaic pixel={m_px}");
        // 模糊中心也收敛至接近均值 ~130
        let b_px = masked.row(60)[60 * 4];
        assert!((b_px as i32 - 130).abs() <= 15, "blur pixel={b_px}");
        // 打码区外的角点 (0,0) 保持绝对原值 250
        assert_eq!(masked.row(0)[0], 250);
    }

    #[test]
    fn undo_redo_document_history_and_number_counter() {
        let mut doc = MarkupDocument::new();
        let mut n1 = MarkupElement::new(0, MarkupTool::Number);
        n1.number_value = 0;
        let id1 = doc.push_element(n1);
        assert_eq!(doc.elements()[0].number_value, 1);
        assert_eq!(doc.peek_next_number(), 2);

        let mut r = MarkupElement::new(0, MarkupTool::Rectangle);
        r.start_pt = PointI::new(10, 10);
        r.end_pt = PointI::new(40, 40);
        let id2 = doc.push_element(r);
        assert_eq!(doc.len(), 2);

        doc.translate_all(5, -3);
        assert_eq!(doc.elements()[1].start_pt, PointI::new(15, 7));

        assert!(doc.undo());
        assert_eq!(doc.elements()[1].start_pt, PointI::new(10, 10));
        assert!(doc.redo());
        assert_eq!(doc.elements()[1].start_pt, PointI::new(15, 7));

        assert!(doc.remove_element(id2).is_some());
        assert_eq!(doc.len(), 1);
        assert!(doc.undo());
        assert_eq!(doc.len(), 2);

        assert!(doc.clear());
        assert!(doc.is_empty());
        assert!(doc.undo());
        assert_eq!(doc.len(), 2);
        assert_eq!(doc.elements()[0].id, id1);
    }

    #[test]
    fn pure_rust_inpaint_plane_fit_and_fmm_telea_converge_without_opencv() {
        // 1. 线性渐变背景中央污染红块 -> 2D 最小二乘平面拟合精准无痕恢复
        let clean_grad = make_gradient_bgra(64, 64);
        let mut polluted = clean_grad.clone();
        let mut mask = ImageBuf::new_zeroed(64, 64, PixelFormat::Gray8).unwrap();
        for y in 24..40u32 {
            let row = polluted.row_mut(y);
            let mrow = mask.row_mut(y);
            for x in 24..40u32 {
                let o = (x as usize) * 4;
                row[o..o + 4].copy_from_slice(&[0, 0, 255, 255]);
                mrow[x as usize] = 255;
            }
        }

        let (repaired_plane, tier, analysis) = inpaint_region_auto(&polluted, &mask, 12, false).unwrap();
        assert_eq!(analysis.scene_kind, InpaintSceneKind::CleanSolidOrGradient);
        assert_eq!(tier, InpaintQualityTier::CleanPlane);
        // 验证中心修复误差极小 (<= 4 色阶) 且 mask 外像素 100% 保持原值
        let mut max_err = 0i32;
        for y in 26..38u32 {
            let r_row = repaired_plane.row(y);
            let c_row = clean_grad.row(y);
            for x in 26..38u32 {
                let o = (x as usize) * 4;
                for c in 0..3 {
                    max_err = max_err.max((r_row[o + c] as i32 - c_row[o + c] as i32).abs());
                }
            }
        }
        assert!(max_err <= 5, "clean plane max error too high: {max_err}");
        assert_eq!(repaired_plane.row(5)[5 * 4..5 * 4 + 4], clean_grad.row(5)[5 * 4..5 * 4 + 4]);

        // 2. 直接验证纯 Rust FMM Telea 算法收敛性（无纯色平面分支，直接跑 FMM 迭代）
        let fmm_out = fmm_telea_inpaint_bgra(&polluted, &mask, 4).unwrap();
        let mut fmm_err_sum = 0u64;
        let mut fmm_cnt = 0u64;
        for y in 26..38u32 {
            let r_row = fmm_out.row(y);
            let c_row = clean_grad.row(y);
            for x in 26..38u32 {
                let o = (x as usize) * 4;
                for c in 0..3 {
                    fmm_err_sum += (r_row[o + c] as i32 - c_row[o + c] as i32).unsigned_abs() as u64;
                    fmm_cnt += 1;
                }
            }
        }
        let fmm_mae = fmm_err_sum as f64 / fmm_cnt as f64;
        assert!(fmm_mae < 12.0, "FMM Telea MAE too high: {fmm_mae:.2}");

        // 3. 验证 InpaintWorkerClient 桥接命令指向 Tools3000_MediaWorker.exe --worker=inpaint
        let transport = Arc::new(MediaWorkerSubprocessTransport::new(
            PathBuf::from("C:\\Tools3000"),
            false,
        ));
        let client = InpaintWorkerClient::new(transport);
        let (exe, args) = client.worker_command_line();
        assert!(exe.to_string_lossy().ends_with("Tools3000_MediaWorker.exe"));
        assert_eq!(args, vec!["--worker=inpaint"]);
    }

    #[test]
    fn issue_464_sidecar_sha256_lru_privacy_gate_and_clipboard_deletion_sync() {
        // 1. 验证内置 FIPS 180-4 SHA-256 标准 NIST 向量
        assert_eq!(
            sha256_hex(b""),
            "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855"
        );
        assert_eq!(
            sha256_hex(b"abc"),
            "ba7816bf8f01cfea414140de5dae2223b00361a396177a9cb410ff61f20015ad"
        );

        // 2. 验证标准化 BGRA 像素哈希 100% 免疫 PNG 重压缩级别差异与全透明像素 RGB 垃圾值
        let mut img_a = make_gradient_bgra(32, 24);
        let mut img_b = img_a.clone();
        // 在全透明像素写入不同 RGB，标准化后必须得出完全一致的哈希
        img_a.row_mut(0)[0..4].copy_from_slice(&[12, 34, 56, 0]);
        img_b.row_mut(0)[0..4].copy_from_slice(&[200, 150, 100, 0]);
        let png_fast = encode_image_png_bytes(&img_a, png::Compression::Fast).unwrap();
        let png_best = encode_image_png_bytes(&img_b, png::Compression::Best).unwrap();
        assert_ne!(png_fast, png_best);
        let dec_a = decode_png_bytes_to_bgra(&png_fast).unwrap();
        let dec_b = decode_png_bytes_to_bgra(&png_best).unwrap();
        assert_eq!(
            compute_image_pixel_hash_hex(&dec_a),
            compute_image_pixel_hash_hex(&dec_b)
        );

        // 3. 隐私开关 /capture/keepEditableLayers = false -> 0 文件落盘
        let dir = unique_temp_dir("sidecar");
        let cfg = Arc::new(ConfigStore::new());
        cfg.set_value(constants::CONFIG_KEEP_EDITABLE_LAYERS, json!(false))
            .unwrap();
        let store = Arc::new(MarkupSidecarStore::with_limits(
            dir.clone(),
            Arc::clone(&cfg),
            3,
            10 * 1024 * 1024,
        ));

        let mut rect = MarkupElement::new(1, MarkupTool::Rectangle);
        rect.start_pt = PointI::new(2, 2);
        rect.end_pt = PointI::new(20, 20);
        let rendered = MarkupRasterizer::composite(&img_a, &[rect.clone()]).unwrap();
        let res_off = store.save_sidecar(&rendered, &img_a, &[rect.clone()]).unwrap();
        assert!(!res_off.saved);
        assert_eq!(store.get_storage_stats().entry_count, 0);

        // 4. 开启开关 -> 正常保存 + 有界 LRU（上限 3 份，写入 4 份淘汰最旧）
        cfg.set_value(constants::CONFIG_KEEP_EDITABLE_LAYERS, json!(true))
            .unwrap();
        let mut hashes = Vec::new();
        for i in 0..4u8 {
            let base_i = ImageBuf::filled_bgra(
                24,
                24,
                PixelFormat::Bgra8Straight,
                [i * 40, 100, 150, 255],
            )
            .unwrap();
            let rend_i = MarkupRasterizer::composite(&base_i, &[rect.clone()]).unwrap();
            let saved = store.save_sidecar(&rend_i, &base_i, &[rect.clone()]).unwrap();
            assert!(saved.saved);
            hashes.push((saved.rendered_hash, rend_i));
        }
        assert_eq!(store.get_storage_stats().entry_count, 3);
        assert!(store.load_sidecar_by_hash(&hashes[0].0).unwrap().is_none());
        assert!(store.load_sidecar_by_hash(&hashes[3].0).unwrap().is_some());

        // 5. 订阅 ClipboardImagesDeletedEvent 联动物理抹除对应未打码 Sidecar
        let bus = Arc::new(EventBus::new());
        let _sub = store.attach_clipboard_deletion_listener(&bus);
        let target_png = encode_image_png_bytes(&hashes[3].1, png::Compression::Best).unwrap();
        bus.publish(&ClipboardImagesDeletedEvent {
            image_paths: Vec::new(),
            preloaded_png_bytes: vec![target_png],
        });
        assert!(store.load_sidecar_by_hash(&hashes[3].0).unwrap().is_none());
        assert_eq!(store.get_storage_stats().entry_count, 2);

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn issue_464_modeless_expand_canvas_true_alpha_recovery_and_hrgn_policy() {
        // 1. 黑/白双底真透明 Alpha 反解数学精度验证（全范围 Alpha 误差 <= 1/255）
        let src_color = [45u8, 130, 220];
        for alpha in 0..=255u8 {
            let a = alpha as u32;
            let inv = 255 - a;
            let black = [
                ((src_color[0] as u32 * a + 127) / 255) as u8,
                ((src_color[1] as u32 * a + 127) / 255) as u8,
                ((src_color[2] as u32 * a + 127) / 255) as u8,
                255,
            ];
            let white = [
                ((src_color[0] as u32 * a + 255 * inv + 127) / 255) as u8,
                ((src_color[1] as u32 * a + 255 * inv + 127) / 255) as u8,
                ((src_color[2] as u32 * a + 255 * inv + 127) / 255) as u8,
                255,
            ];
            let rec = recover_true_alpha_pixel([0, 0, 0, 0], black, white);
            assert!(
                (rec[3] as i32 - alpha as i32).abs() <= 1,
                "alpha={alpha}, recovered={}",
                rec[3]
            );
        }

        // 2. 端到端外扩画布导出：原图 40x40 位于 (20, 20)，向外扩成 (0, 0, 80, 80)，
        //    在外扩透明区域绘制半透明红矩形，验证空白外扩区 Alpha=0、标注区精确恢复半透明 Alpha、原图区 Alpha=255
        let base = ImageBuf::filled_bgra(40, 40, PixelFormat::Bgra8Straight, [200, 180, 160, 255])
            .unwrap();
        let mut elem = MarkupElement::new(1, MarkupTool::Rectangle);
        elem.start_pt = PointI::new(2, 2);
        elem.end_pt = PointI::new(16, 16);
        elem.fill = true;
        elem.shape_border_enabled = false;
        elem.shape_fill_color = MarkupColor::rgba(220, 60, 80, 128);

        let composed = compose_expanded_output(
            &base,
            PointI::new(20, 20),
            RectI::new(0, 0, 80, 80),
            &[elem],
        )
        .unwrap();
        assert!(composed.has_transparency);
        assert_eq!(composed.composited.width(), 80);
        assert_eq!(composed.composited.height(), 80);
        // 空白外扩角点 (75, 75) 必须保持完全透明 A = 0
        assert_eq!(composed.composited.row(75)[75 * 4 + 3], 0);
        // 原图内部 (40, 40) 保持不透明原色
        assert_eq!(
            &composed.composited.row(40)[40 * 4..40 * 4 + 4],
            &[200, 180, 160, 255]
        );
        // 外扩区内的半透明标注中心 (9, 9) Alpha 误差 <= 1/255
        let mark_px = &composed.composited.row(9)[9 * 4..9 * 4 + 4];
        assert!(
            (mark_px[3] as i32 - 128).abs() <= 1,
            "recovered alpha={} expected ~128",
            mark_px[3]
        );

        // 3. HRGN 穿透策略验证：拖拽/标绘期解除 HRGN，静止态采集复合矩形并集
        let mut flags = ModelessInteractionFlags::default();
        assert!(!should_relax_modeless_hit_region(&flags));
        flags.adjusting_selection = true;
        assert!(should_relax_modeless_hit_region(&flags));

        let rects = collect_modeless_interactive_rects(&ModelessOverlayLayoutSnapshot {
            surface_width: 1920,
            surface_height: 1080,
            dpi_scale: 1.5,
            selection_rect: RectI::new(100, 100, 500, 400),
            primary_toolbar_rect: RectF::new(100.0, 412.0, 480.0, 452.0),
            ..Default::default()
        });
        assert_eq!(rects.len(), 2);
    }

    #[test]
    fn single_source_watermark_prevents_double_stamp_and_beauty_shell_works() {
        let base = ImageBuf::filled_bgra(200, 120, PixelFormat::Bgra8Straight, [245, 245, 245, 255])
            .unwrap();
        let wm_cfg = WatermarkConfig {
            enabled: true,
            mode: WatermarkMode::TiledTraceability,
            text_template: "{user} {date} {time}".to_string(),
            opacity: 0.25,
            ..Default::default()
        };
        let ctx = WatermarkContext {
            user: "Alice".to_string(),
            host: "PC01".to_string(),
            ip: "10.0.0.1".to_string(),
            date: "2026-10-01".to_string(),
            time: "09:30".to_string(),
        };

        let mut artifact = ExportWatermarkArtifact::unwatermarked(base.clone());
        assert!(WatermarkRenderer::apply_once_for_export(
            &mut artifact,
            &wm_cfg,
            &ctx,
            None
        ));
        let after_first = artifact.image.clone();
        assert_ne!(after_first.as_bytes(), base.as_bytes());
        // 二次调用被单源幂等守卫阻断，杜绝双水印与跨分钟 Hash 漂移
        let ctx_next_min = WatermarkContext {
            time: "09:31".to_string(),
            ..ctx.clone()
        };
        assert!(!WatermarkRenderer::apply_once_for_export(
            &mut artifact,
            &wm_cfg,
            &ctx_next_min,
            None
        ));
        assert_eq!(artifact.apply_count, 1);
        assert_eq!(artifact.image.as_bytes(), after_first.as_bytes());

        // 美化套壳：画布衬底与撕裂边缘形态验证
        let canvas_opt = BeautyShellOptions {
            enabled: true,
            style: BeautyShellStyle::Canvas,
            padding: 20,
            corner_radius: 12.0,
            bg_type: BeautyBackgroundType::StudioSlate,
            ..Default::default()
        };
        let beautified = BeautyShell::apply(&base, &canvas_opt).unwrap();
        assert_eq!(beautified.width(), 240);
        assert_eq!(beautified.height(), 160);
        // 外框同心圆角角点应透明
        assert_eq!(beautified.row(0)[3], 0);

        let torn_opt = BeautyShellOptions {
            enabled: true,
            style: BeautyShellStyle::TornEdge,
            torn_edges_mask: BEAUTY_TORN_BOTTOM,
            ..Default::default()
        };
        let torn = BeautyShell::apply(&base, &torn_opt).unwrap();
        assert!(torn.width() > base.width() && torn.height() > base.height());
    }

    #[test]
    fn text_replace_translate_firewall_and_feature_module_rpcs() {
        // 1. 原位翻译防火墙与排版约束
        assert!(should_skip_translation("SELECT * FROM users WHERE id = 1;"));
        assert!(!should_skip_translation("Select an item from the list."));
        assert!(should_skip_translation("ZZ00445707"));
        assert!(should_skip_translation("(0fa443b)"));
        assert_eq!(
            classify_structured_line_head("fix(capture): avoid double watermark"),
            StructuredLineHeadKind::ConventionalCommit
        );
        assert_eq!(
            classify_structured_line_tail("Fix pin crash (#472)"),
            StructuredLineTailKind::IssueOrCommitRef
        );

        let layout = solve_in_place_translate_layout(
            "这是一段较长的中文原位翻译示例文案，用于验证自动换行与字号自适应收敛。",
            &InPlaceTranslateLayoutConstraints {
                target_box: RectI::new(0, 0, 140, 48),
                preferred_font_px: 18.0,
                min_font_px: 10.0,
                ..Default::default()
            },
        );
        assert!(layout.lines.len() >= 2);
        assert!(layout.font_size_px <= 18.0 && layout.font_size_px >= 10.0);

        // 2. FeatureModule 注册核心路由 capture.getEditableLayersStats / clearEditableLayers
        let dir = unique_temp_dir("module");
        let cfg = Arc::new(ConfigStore::new());
        let store = Arc::new(MarkupSidecarStore::new(dir.clone(), Arc::clone(&cfg)));
        let module = CaptureMarkupModule::new(Arc::clone(&cfg), Arc::clone(&store));

        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(module)).unwrap();
        assert_eq!(
            reg.descriptors_in_domain(FaultDomain::CoreHost)[0].id,
            "capture_markup"
        );

        let stats_resp = reg.dispatch_rpc(&RpcRequest {
            method: "capture.getEditableLayersStats".to_string(),
            trace_id: "mk-1".to_string(),
            payload: json!({}),
        });
        assert!(stats_resp.ok);
        assert_eq!(stats_resp.data.unwrap()["entryCount"], 0);

        let clear_resp = reg.dispatch_rpc(&RpcRequest {
            method: "capture.clearEditableLayers".to_string(),
            trace_id: "mk-2".to_string(),
            payload: json!({}),
        });
        assert!(clear_resp.ok);

        let _ = std::fs::remove_dir_all(&dir);
    }

    struct MockInpaintTransport {
        calls: Arc<AtomicUsize>,
        emit_hallucination: bool,
    }

    impl InpaintWorkerTransport for MockInpaintTransport {
        fn worker_command_line(&self) -> (PathBuf, Vec<String>) {
            (
                PathBuf::from("Tools3000_MediaWorker.exe"),
                vec!["--worker=inpaint".to_string()],
            )
        }

        fn is_available(&self) -> bool {
            true
        }

        fn infer(&self, req: &InpaintWorkerRequest) -> Result<InpaintWorkerResponse, String> {
            self.calls.fetch_add(1, Ordering::SeqCst);
            let mut out = req.context_bgra.clone();
            if self.emit_hallucination {
                // 刻意在 mask 内填极高反差黑白条纹触发防幻觉质量门禁
                for y in 0..out.height() {
                    let mrow = req.mask_gray8.row(y);
                    let drow = out.row_mut(y);
                    for (x, &mv) in mrow.iter().enumerate() {
                        if mv > 0 {
                            let v = if (x & 1) == 0 { 255u8 } else { 0u8 };
                            let o = x * 4;
                            drow[o..o + 4].copy_from_slice(&[v, v, v, 255]);
                        }
                    }
                }
            }
            Ok(InpaintWorkerResponse {
                repaired_bgra: out,
                used_gpu: true,
            })
        }
    }

    #[test]
    fn inpaint_worker_client_mock_ai_refine_cache_and_pyramid_telea() {
        // 构造高频纹理图触发 ComplexTexture 场景路由
        let mut tex = ImageBuf::new_zeroed(64, 64, PixelFormat::Bgra8Straight).unwrap();
        for y in 0..64u32 {
            let row = tex.row_mut(y);
            for x in 0..64u32 {
                let o = (x as usize) * 4;
                let v = (((x * 37 + y * 59) ^ (x * y)) % 200 + 28) as u8;
                row[o..o + 4].copy_from_slice(&[v, v.wrapping_add(20), v.wrapping_sub(15), 255]);
            }
        }
        let mut mask = ImageBuf::new_zeroed(64, 64, PixelFormat::Gray8).unwrap();
        for y in 24..38u32 {
            mask.row_mut(y)[24..38].fill(255);
        }

        let calls = Arc::new(AtomicUsize::new(0));
        let client = InpaintWorkerClient::new(Arc::new(MockInpaintTransport {
            calls: Arc::clone(&calls),
            emit_hallucination: false,
        }));
        let (_, tier1) = client.inpaint_with_fallback(&tex, &mask, 12, 99).unwrap();
        assert_eq!(tier1, InpaintQualityTier::AiRefined);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        // 相同 cache_key 第二次命中 LRU 缓存，不重复调 Worker
        let (_, tier2) = client.inpaint_with_fallback(&tex, &mask, 12, 99).unwrap();
        assert_eq!(tier2, InpaintQualityTier::AiRefined);
        assert_eq!(calls.load(Ordering::SeqCst), 1);
        assert_eq!(client.cached_entries(), 1);

        // 平滑背景上 AI 输出高对比条纹伪影必须被防幻觉门禁拦截
        let flat = ImageBuf::filled_bgra(48, 48, PixelFormat::Bgra8Straight, [220, 220, 220, 255])
            .unwrap();
        let mut flat_mask = ImageBuf::new_zeroed(48, 48, PixelFormat::Gray8).unwrap();
        let mut bad_ai = flat.clone();
        for y in 16..32u32 {
            let mrow = flat_mask.row_mut(y);
            let brow = bad_ai.row_mut(y);
            for x in 16..32usize {
                mrow[x] = 255;
                let v = if (x & 1) == 0 { 255u8 } else { 0u8 };
                brow[x * 4..x * 4 + 4].copy_from_slice(&[v, v, v, 255]);
            }
        }
        assert!(!validate_ai_inpaint_quality(&flat, &bad_ai, &flat_mask));

        // 大尺寸图验证金字塔降采样路径 (interactive_preview=true, >128px)
        let big = make_gradient_bgra(180, 180);
        let mut big_mask = ImageBuf::new_zeroed(180, 180, PixelFormat::Gray8).unwrap();
        for y in 70..110u32 {
            big_mask.row_mut(y)[70..110].fill(255);
        }
        let pyr = render_fast_pyramid_telea(&big, &big_mask, 16, true).unwrap();
        assert_eq!(pyr.width(), 180);
        assert_eq!(pyr.row(5)[5 * 4..5 * 4 + 4], big.row(5)[5 * 4..5 * 4 + 4]);
    }

    #[test]
    fn sidecar_replace_base_pruning_and_byte_budget_eviction() {
        let dir = unique_temp_dir("sidecar_prune");
        let cfg = Arc::new(ConfigStore::new());
        let store = MarkupSidecarStore::with_limits(dir.clone(), Arc::clone(&cfg), 100, 1024 * 1024);

        let clean_base = make_gradient_bgra(32, 32);
        let mut r1 = MarkupElement::new(1, MarkupTool::Rectangle);
        r1.start_pt = PointI::new(2, 2);
        r1.end_pt = PointI::new(14, 14);
        let mut r2 = r1.clone();
        r2.end_pt = PointI::new(28, 28);

        let rend1 = MarkupRasterizer::composite(&clean_base, &[r1.clone()]).unwrap();
        let rend2 = MarkupRasterizer::composite(&clean_base, &[r2.clone()]).unwrap();
        let s1 = store.save_sidecar(&rend1, &clean_base, &[r1]).unwrap();
        let s2 = store.save_sidecar(&rend2, &clean_base, &[r2]).unwrap();
        assert_eq!(s1.base_hash, s2.base_hash);
        assert_eq!(store.get_storage_stats().entry_count, 2);

        // replace_base 策略清理同底图旧版本，仅保留 s2
        let pruned = store.prune_other_sidecars_for_base_hash(&s2.base_hash, &s2.rendered_hash);
        assert_eq!(pruned, 1);
        assert_eq!(store.get_storage_stats().entry_count, 1);
        assert!(store.load_sidecar_by_hash(&s1.rendered_hash).unwrap().is_none());
        assert!(store.load_sidecar_by_hash(&s2.rendered_hash).unwrap().is_some());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn rasterizer_covers_remaining_vector_tools_and_text_replace_reflow() {
        let base = ImageBuf::filled_bgra(180, 140, PixelFormat::Bgra8Straight, [250, 250, 250, 255])
            .unwrap();

        let mut ell = MarkupElement::new(1, MarkupTool::Ellipse);
        ell.start_pt = PointI::new(10, 10);
        ell.end_pt = PointI::new(50, 40);
        ell.fill = true;

        let mut dash = MarkupElement::new(2, MarkupTool::DashedLine);
        dash.start_pt = PointI::new(60, 15);
        dash.end_pt = PointI::new(160, 15);

        let mut pen = MarkupElement::new(3, MarkupTool::Pen);
        pen.smooth_curve = true;
        pen.pen_points = vec![
            PointI::new(10, 60),
            PointI::new(30, 80),
            PointI::new(50, 55),
            PointI::new(70, 75),
        ];

        let mut hl = MarkupElement::new(4, MarkupTool::Highlight);
        hl.text_markup_mode = TextMarkupMode::WavyUnderline;
        hl.text_spans = vec![RectI::new(80, 40, 150, 56)];

        let mut spot = MarkupElement::new(5, MarkupTool::Spotlight);
        spot.start_pt = PointI::new(20, 20);
        spot.end_pt = PointI::new(140, 110);
        spot.spotlight_ellipse = true;
        spot.spotlight_border = true;

        let mut ctext = MarkupElement::new(6, MarkupTool::CurvedText);
        ctext.start_pt = PointI::new(20, 120);
        ctext.end_pt = PointI::new(150, 120);
        ctext.text = "ARC".to_string();

        let mut mag = MarkupElement::new(7, MarkupTool::Magnifier);
        mag.start_pt = PointI::new(40, 40);
        mag.end_pt = PointI::new(120, 80);
        mag.magnifier_radius = 24;

        let rendered =
            MarkupRasterizer::composite(&base, &[ell, dash, pen, hl, spot, ctext, mag]).unwrap();
        // 聚光灯外角点 (2, 2) 应显著暗化（小于原 250）
        assert!(rendered.row(2)[2 * 4] < 160);

        // 原位文字替换 + 同行右侧 tail 顺延让位验证
        let mut tr_canvas =
            ImageBuf::filled_bgra(200, 60, PixelFormat::Bgra8Straight, [240, 240, 240, 255])
                .unwrap();
        // 在 (10..40, 18..36) 画深色“旧文字”色块，在 (50..70, 18..36) 画蓝色右侧尾块
        for y in 18..36u32 {
            let row = tr_canvas.row_mut(y);
            for x in 14..36usize {
                row[x * 4..x * 4 + 4].copy_from_slice(&[20, 20, 20, 255]);
            }
            for x in 50..70usize {
                row[x * 4..x * 4 + 4].copy_from_slice(&[230, 40, 20, 255]);
            }
        }
        let spec = TextReplaceRenderSpec {
            source_rect: RectI::new(10, 18, 40, 36),
            char_boxes: Vec::new(),
            original_text: "OLD".to_string(),
            new_text: "LONGERTEXT".to_string(),
            text_color: MarkupColor::BLACK,
            font_size_px: 15.0,
            font_weight: 400,
            font_class: TextReplaceFontClass::UiSans,
            offset_x: 0.0,
            offset_y: 0.0,
            bg_mode: TextReplaceBgMode::CleanPlane,
            style_initialized: false,
            reflow_right_tail: true,
            right_tail_rect: RectI::new(50, 18, 70, 36),
        };
        let cov = TextReplaceEngine::render_replacement(&mut tr_canvas, &spec).unwrap();
        assert!(cov.right > 40);
        let metrics = TextReplaceEngine::compute_edit_overlay_metrics(&spec, 4, false);
        assert!(metrics.valid && metrics.caret_x > metrics.draw_text_x);
    }

    #[test]
    fn watermark_policy_forced_legacy_cleanup_and_toolbar_popup_exclusivity() {
        // 1. 历史错写旧键单向迁移并清理 + policy_forced 锁定拒绝关闭
        let cfg = ConfigStore::from_value(json!({
            "capture": { "watermark": { "enabled": true } }
        }));
        assert!(WatermarkRenderer::is_global_enabled(&cfg, false));
        assert!(cfg.get_or(constants::CONFIG_WATERMARK_ENABLED, false));
        assert!(!cfg.has(constants::CONFIG_LEGACY_WATERMARK_ENABLED));
        // 企业策略强制锁定时拒绝关闭
        assert!(!WatermarkRenderer::set_global_enabled(&cfg, false, true));
        assert!(WatermarkRenderer::is_global_enabled(&cfg, true));

        // 2. 工具栏弹层互斥状态机验证 (9 分支 ActiveCapturePopup)
        let mut tb = CaptureToolbarState::default();
        tb.toggle_style_popover(StylePopoverType::ShapeFill);
        assert_eq!(tb.active_popover(), StylePopoverType::ShapeFill);
        tb.toggle_slider_popup(SliderPopupType::StrokeWidth);
        assert_eq!(tb.active_popover(), StylePopoverType::None);
        assert_eq!(tb.active_slider(), SliderPopupType::StrokeWidth);
        tb.toggle_dropdown(DropdownType::ArrowStyle);
        assert_eq!(tb.active_slider(), SliderPopupType::None);
        assert_eq!(tb.active_dropdown(), DropdownType::ArrowStyle);
        tb.select_tool(MarkupTool::Number);
        assert!(!tb.has_any_popup_open());
        assert!(tb.preferences.current_fill_mode);
    }

    #[test]
    fn all_8_arrow_styles_10_line_caps_magnifier_callouts_and_number_formats_render() {
        let base =
            ImageBuf::filled_bgra(320, 240, PixelFormat::Bgra8Straight, [242, 244, 248, 255])
                .unwrap();

        let mut elems = Vec::new();
        for i in 0..8u8 {
            let mut a = MarkupElement::new(i as u64 + 1, MarkupTool::Arrow);
            a.arrow_style = ArrowStyle::from_u8(i);
            a.arrow_shadow = i % 2 == 0;
            a.start_pt = PointI::new(20, 20 + i as i32 * 24);
            a.end_pt = PointI::new(150, 20 + i as i32 * 24);
            a.color = MarkupColor::BLUE;
            elems.push(a);
        }

        for i in 0..10u8 {
            let mut l = MarkupElement::new(20 + i as u64, MarkupTool::Line);
            l.start_cap = LineCapStyle::from_u8(i);
            l.end_cap = LineCapStyle::from_u8((i + 1) % 10);
            l.start_pt = PointI::new(170, 16 + i as i32 * 18);
            l.end_pt = PointI::new(290, 16 + i as i32 * 18);
            l.color = MarkupColor::RED;
            elems.push(l);
        }

        for (idx, fmt) in [
            NumberFormat::Arabic,
            NumberFormat::UpperAlpha,
            NumberFormat::LowerAlpha,
            NumberFormat::Roman,
            NumberFormat::Chinese,
        ]
        .into_iter()
        .enumerate()
        {
            let mut n = MarkupElement::new(40 + idx as u64, MarkupTool::Number);
            n.number_format = fmt;
            n.number_value = 4;
            n.number_shape = if idx % 2 == 0 {
                NumberBadgeShape::Circle
            } else {
                NumberBadgeShape::RoundedSquare
            };
            n.start_pt = PointI::new(30 + idx as i32 * 45, 220);
            elems.push(n);
        }

        let out = MarkupRasterizer::composite(&base, &elems).unwrap();
        assert_ne!(out.as_bytes(), base.as_bytes());
        // 验证第 7 种实心锥形尖尾箭头终点近邻存在蓝色绘制像素
        let tip_px = &out.row(20 + 7 * 24)[146 * 4..146 * 4 + 4];
        assert!(tip_px[0] > tip_px[2], "solid tapered arrow tip should be blue");
    }
}
