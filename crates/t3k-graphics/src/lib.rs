//! `t3k-graphics` — Tools3000 全仓统一纯 Rust 2024 + 微软 `windows 0.101.0` Direct2D / DirectComposition / DXGI 图形合成底座。
//!
//! 零 C++、零 OpenCV、零 Slint、零冷启动 GPU DLL 预载，供 Phase 4 原生浮层全家桶、
//! Phase 5 OCR 界面与 Phase 6 截图/贴图/长图/录屏演播室统一消费。

pub mod avoidance;
pub mod color_pipeline;
pub mod corner_radius;
pub mod first_run_guide;
pub mod glass_bar;
pub mod gpu_context;
pub mod gpu_ops;
pub mod image_buf;
pub mod ops;
pub mod palette;
pub mod seasonal;
pub mod types;
pub mod vector_icons;

pub use avoidance::{
    HudAnchorEdge, HudAvoidanceEngine, HudObstacle, HudObstacleType, HudPlacementConfig,
    HudPlacementResult, MonitorWorkArea,
};
pub use color_pipeline::{
    CaptureDisplayPaletteCache, DEFAULT_SDR_WHITE_NITS, DisplayColorTransform,
    DisplayColorTransformExt, HdrToneMap, IccTrc, SCRGB_REFERENCE_WHITE_NITS,
    f32_to_half_float, half_float_to_f32, is_os_advanced_color_active, map_theme_palette,
    parse_icc_display_transform, pq10_decode_nits_lut, resolve_transform_for_device,
};
pub use corner_radius::{
    CornerHandle, CornerProximityState, CornerRadiusHelper, CornerRadiusTarget, FramelessNcAction,
    WindowCornerAction, WindowCornerPolicyInput, apply_universal_rounded_corners,
    decide_frameless_nc_message, decide_window_corner_action, handle_frameless_non_client_message,
    should_use_region_fallback_for_rounded_corners,
};
pub use first_run_guide::{
    CAPTURE_FIRST_RUN_GUIDE_TIP_ID, CaptureFirstRunGuideState, FIRST_RUN_GUIDE_BUTTON_COUNT,
    FirstRunGuideActiveColors, FirstRunGuideClickOutcome, FirstRunGuideGateInput,
    FirstRunGuideHit, FirstRunGuideLabels, FirstRunGuideTextWidths, apply_first_run_guide_click,
    compute_first_run_guide_layout, hit_test_first_run_guide,
    resolve_first_run_guide_active_button_colors, resolve_first_run_guide_labels,
    should_show_capture_first_run_guide,
};
pub use glass_bar::{
    BACKDROP_MAX_LONG_EDGE, BACKDROP_SIGMA_MAX, BACKDROP_SIGMA_MIN, BACKDROP_SIGMA_RATIO,
    BACKDROP_VIBRANCY_BOOST, BackdropCacheAction, BackdropCacheQuery, BackdropPreset,
    ButtonPillState, GLASS_SHADOW_PAD_BOTTOM_DIP, GLASS_SHADOW_PAD_SIDE_DIP,
    GLASS_SHADOW_PAD_TOP_DIP, GlassBackdropCache, GlassBackdropContext, GlassPanelRenderPlan,
    GlassPanelStyle, build_frosted_backdrop, capture_screen_rect_bgra,
    compute_backdrop_brush_transform, compute_light_frosted_sigma, d2d_ellipse,
    draw_all_weather_white_rim, draw_button_pill, draw_glass_panel, draw_separator,
    draw_stop_action_pill, evaluate_backdrop_cache_action, expand_rect_for_glass_shadow,
    remap_pixel_to_luminosity_corridor, resolve_glass_panel_render_plan, upload_backdrop_bitmap,
};
pub use gpu_context::{
    AdapterCandidate, AdapterSelectionPlan, GpuBackendKind, SharedD2dDeviceBundle,
    SharedGpuContext, WARP_ADAPTER_DEVICE_ID, WARP_ADAPTER_VENDOR_ID, describe_dxgi_adapter,
    format_dxgi_adapter_ascii, is_hresult_s_ok, is_software_adapter_description,
    is_software_dxgi_adapter, is_warp_simulation_env_enabled, select_adapter_plan,
    trim_d2d_render_target_resources, trim_d3d11_device_resources,
};
pub use image_buf::{
    AlignedSwsBuffer, ImageBuf, ImageLease, MAX_SAFE_IMAGE_DIM, PixelFormat, SWS_ROW_ALIGNMENT,
    SWS_TAIL_PADDING_BYTES, SwsPreparedView, align_sws_stride_64, boost_saturation_bgra,
    box_blur_3pass, convert_format, gaussian_blur_separable, premultiply_bgra_pixel, resize_area,
    resize_bilinear, rgb_to_luma_u8, unpremultiply_bgra_pixel,
};
pub use palette::{
    ACCENT_PRESETS, ACCENT_PRESET_IDS, AccentSpec, CaptureHudPalette, CaptureHudRimTokens,
    DEFAULT_ACCENT_TEXT_MIN_CONTRAST, FloatingOverlayStyle, STANDARD_DPI, ShortcutHintMetrics,
    SurfaceMaterial, ThemePalette, WCAG_AAA_CONTRAST_RATIO, composite_over, contrasting_ink,
    ensure_accessible_accent_text, find_accent_spec, normalize_accent_id, parse_accent_id,
    parse_hex_color, resolve_accent_color, should_use_frosted_backdrop, srgb_channel_to_linear,
    srgb_relative_luminance, wcag_contrast_ratio,
};
pub use seasonal::{
    EXPOSE_SEASONAL_DEBUG_CONTROLS, MAX_SEASONAL_VISUAL_WEIGHT, SeasonalAmbientMode, SeasonalDate,
    SeasonalDecorationsMode, SeasonalMotionMode, SeasonalResolveInput, SeasonalTheme,
    SeasonalToolbarDecorator, SeasonalToolbarPlacement, compute_seasonal_toolbar_placement,
    is_east_asian_lunar_culture, is_non_christmas_culture, resolve_seasonal_theme,
    resolve_seasonal_theme_with_capabilities,
};
pub use types::{
    ColorF, D2dTypeExt, GraphicsError, PointF, RectF, RectI, SizeF, Vector2Ext, Win32RectExt,
    color_from_d2d, point_from_vector2, rect_from_d2d, rect_from_win32, size_from_d2d,
};
pub use vector_icons::{
    ICON_OPTICAL_VIEWPORT_RATIO, ICON_VIEWBOX_SIZE, IconPaintMode, ParsedSvgPath, SvgPathCommand,
    VectorIconGeometryCache, VectorIconId, build_d2d_path_geometry, parse_svg_path,
};
