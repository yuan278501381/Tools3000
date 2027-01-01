//! `t3k-capture-grab` — Tools3000 纯 Rust 2024 多屏 DirectComposition 硬件采图、纯 Rust 视觉边缘吸附与覆盖层宿主底座。
//!
//! 零 OpenCV、零循环依赖（经 `traits::OverlaySceneRenderer` / `OverlayInputHandler` 向后续 `t3k-capture-markup` 开放）：
//! - `backend` & `cursor_composite`: `CaptureBackend` Trait、DXGI/WGC/Per-Monitor GDI 切片、多线程并行 HDR FP16/PQ10 色调映射、相交裁剪 Blit、旋转屏变换、真实光标双背景合成与 `Arc<ImageBuf>` 零拷贝冻结帧租约；
//! - `element_detector` & `detection_motion`: `WindowElementDetector` 冻屏 Z-Order 快照、后台 MTA 四级 UIA/MSAA 异步探测、纯 Rust 3x3 Sobel/Canny + 形态学闭运算 + 矩形度/周长比视觉卡片门禁、`#488` 10/16 DIP 施密特滞回、260ms 防缓存毒化与临界阻尼弹簧防闪烁动效引擎；
//! - `multi_monitor` & `dirty_bounds`: `#501` DirectComposition 多屏硬件管线、`PhysicalMonitorArea` 物理 DPI vs 有效缩放分离与任务栏多屏防传送、WinServer 2019 脏区并集 SSOT 与 1000Hz 指针合批；
//! - `focus_policy` & `selection` & `history` & `history_codec`: `#554` 修饰键自愈与模态焦点恢复、负坐标多屏选区几何与文件名模板、`CaptureHistory` (16MB 预算 + WIC PNG 压缩缓存 + `index.json` 原子持久化) / `CaptureRegionHistory` (`/capture/regionHistoryItems` 持久化)；
//! - `traits`: 依赖倒置渲染/输入扩展接口；
//! - `module`: `CaptureGrabFeatureModule` (`FeatureModule` 实现)。

#[cfg(feature = "full")]
pub mod backend;
#[cfg(feature = "full")]
pub mod capture_state;
#[cfg(feature = "full")]
pub mod cursor_composite;
#[cfg(feature = "full")]
pub mod detection_motion;
#[cfg(feature = "full")]
pub mod dirty_bounds;
#[cfg(feature = "full")]
pub mod element_detector;
pub mod focus_policy;
pub mod history;
#[cfg(feature = "full")]
pub mod history_codec;
pub mod module;
pub mod multi_monitor;
pub mod selection;
#[cfg(feature = "full")]
pub mod traits;

#[cfg(feature = "full")]
pub use backend::{
    CapturableWindowInfo, CaptureBackend, CaptureBackendError, CaptureBackendInfo,
    CaptureBackendKind, CapturePixelFormat, CaptureRegion, DisplayRotation, DxgiDuplicationBackend,
    FrozenFrameLease, HdrDisplayInfo, HdrSurfaceFormat, LetterboxRect, PerMonitorGdiBackend,
    SyntheticMemoryBackend, WgcWindowCaptureBackend, blit_hdr_slice_clipped_into_virtual_canvas,
    blit_slice_into_virtual_canvas, compose_per_monitor_slices, compute_window_letterbox_rect,
    is_capturable_top_level_window_meta, is_synthetic_memory_backend_id,
    is_wgc_window_capture_supported, orient_dxgi_surface_to_desktop_rect,
    resolve_hdr_slice_for_rect, select_capture_backend_preference, tone_map_hdr_fp16_surface,
    tone_map_hdr_fp16_surface_strided, tone_map_hdr_pq10_surface,
    tone_map_hdr_pq10_surface_strided, transform_rotated_bgra_surface,
};
#[cfg(feature = "full")]
pub use capture_state::{
    CaptureDeliveryPolicy, CaptureRecordSetupModel, CaptureSessionController,
    CaptureSessionVariant, HistoryRecallSessionState, LiveScreenshotSessionState,
    LongCanvasViewState, ModelessPinEditSessionState, RecordRegionSessionState,
    RecordTargetKind, RecordingDeliveryPlan,
};
#[cfg(feature = "full")]
pub use cursor_composite::{blend_cursor_bgra_onto_canvas, composite_live_cursor_onto_bgra};
#[cfg(feature = "full")]
pub use detection_motion::{
    CROSS_WINDOW_COARSE_DEFER_MS, CursorDetectionAction, CursorDetectionContext,
    CursorVelocityTracker, DWELL_COMMIT_MAX_SPEED_PX_PER_SEC, DWELL_IDLE_COMMIT_MS,
    DetectionOscillationFilter, EXPANSION_AREA_RATIO_THRESHOLD, EXPANSION_CONTAINMENT_THRESHOLD,
    EXPANSION_DWELL_MS, EXPANSION_DWELL_RECHECK_MS, EXPANSION_MIN_TARGET_AREA_PX2,
    EXPANSION_SPRING_DAMPING, EXPANSION_SPRING_STIFFNESS, FAST_SWEEP_ENTER_SPEED_PX_PER_SEC,
    FAST_SWEEP_EXIT_SPEED_PX_PER_SEC, FAST_SWEEP_IDLE_SETTLE_MS, FAST_SWEEP_SETTLE_MS,
    HIERARCHY_LOCK_GUARD_MARGIN_DIP, HIERARCHY_SPRING_DAMPING, HIERARCHY_SPRING_STIFFNESS,
    HIERARCHY_UNLOCK_DISTANCE_DIP, HOVER_DEBOUNCE_SPEED_DIP_PER_SEC, HOVER_MICRO_JITTER_DIP,
    HOVER_PROBE_DEBOUNCE_MS, OSCILLATION_BOUNDARY_MARGIN_DIP, OSCILLATION_GUARD_WINDOW_MS,
    OSCILLATION_NEAR_COINCIDENT_IOU, OSCILLATION_NESTED_CONTAINMENT_THRESHOLD,
    OSCILLATION_PREV_MATCH_IOU, OSCILLATION_SIBLING_DISJOINT_IOU, OscillationFilterDecision,
    OscillationFilterInput, RefinedCandidateDecision, SelectionSpringAnimator,
    compute_clamped_qpc_dt_seconds, decide_cursor_detection_transition,
    decide_refined_candidate_commit, is_coarse_window_only_candidates,
    is_significant_expansion_fallback, should_commit_deferred_expansion,
    should_debounce_hover_probe, should_defer_coarse_fallback_while_async_in_flight,
    should_ignore_partial_timeout_expansion, should_preserve_user_locked_hierarchy,
    step_selection_spring_axis, step_selection_spring_axis_with_params, step_selection_spring_rect,
    step_selection_spring_rect_with_params,
};
#[cfg(feature = "full")]
pub use dirty_bounds::{
    ActivePopupOverlayState, BeautyShellFingerprint, CaptureOverlaySceneState,
    OverlayLifecycleState, OverlayModeKind, ToolbarDragSceneCache, ToolbarDragSceneCacheKey,
    build_toolbar_drag_scene_cache_key, can_use_toolbar_drag_scene_cache,
    can_use_toolbar_drag_scene_cache_for_state, collect_dynamic_hud_bounds,
    glass_shadow_padding_dips, is_toolbar_drag_scene_cache_valid, merge_visual_bounds,
    should_use_fast_glass_mode,
};
#[cfg(feature = "full")]
pub use element_detector::{
    ASYNC_REFINE_AWAIT_FALLBACK_MS, ASYNC_REFINE_IN_FLIGHT_MAX_WAIT_MS,
    AsyncRefinedHierarchyResult, BrowserContentChildSnapshot, CAPTURE_OVERLAY_CLASS_NAME,
    CachedChildHwndSnapshot, DetectedCandidateKind, DetectedElementCandidate, DirectProbeSummary,
    ElementDetectGranularity, FrozenPointCacheKey, FrozenPointDetectionCache,
    ResolvedHierarchyTarget, SCROLL_CAPTURE_OVERLAY_CLASS_NAME, TopWindowSnapshot,
    UiaPathNodePolicyDecision, UiaPathNodePolicyInput, VISUAL_CARD_MAX_PERIMETER_RATIO,
    VISUAL_CARD_MIN_RECTANGULARITY, WINDOW_FRAME_EDGE_MAGNET_ENTER_DIP,
    WINDOW_FRAME_EDGE_MAGNET_EXIT_DIP, WINDOW_FRAME_OUTER_SLOP_DIP, WindowElementDetector,
    capture_top_level_window_snapshot, compute_rect_iou, compute_sobel_canny_edges_3x3,
    detect_visual_card_region_at_point, distance_outside_rect_px, evaluate_uia_path_node_policy,
    is_any_capture_overlay_covering_point, is_concrete_leaf_uia_control_type,
    is_direct_probe_result_sufficient, is_eligible_for_window_frame_outer_slop,
    is_fragment_candidate_for_standard_mode, is_generic_container_uia_control_type,
    is_giant_virtual_grid_class_name, is_giant_virtual_grid_process_name,
    is_interactive_leaf_uia_control_type, is_point_in_window_frame_edge_band,
    is_point_in_window_frame_outer_slop, is_point_in_window_non_client_gap,
    is_preferred_browser_content_child_class, is_self_capture_overlay_class,
    is_semantic_structural_container_control_type, is_unsafe_deep_probe_cad_or_3d_process_name,
    is_within_detection_spatial_deadzone, map_msaa_role_id_to_uia_control_type,
    morphological_close_3x3, morphological_dilate_3x3, morphological_erode_3x3,
    normalize_element_hierarchy_with_policy, resolve_default_hierarchy_index_base,
    resolve_hierarchy_selection_target, resolve_uia_control_corner_radius,
    resolve_window_frame_edge_magnet_dip, scale_window_frame_band_px,
    scan_child_hwnds_for_top_window, should_cache_async_refine_result,
    should_exclude_overlay_window, should_prefer_window_frame_by_default,
    should_skip_deep_accessibility_probe, should_skip_deep_accessibility_probe_for_hwnd,
    snap_browser_uia_rect_to_frozen_edges, uia_control_type,
};
pub use focus_policy::{
    CaptureNormalizedModifiers, CaptureOverlayFocusPolicy, CaptureRawModifierState,
    CaptureShortcutAction, ModalFocusRecoveryContext, UnlockPulseKind,
    evaluate_core_capture_shortcut, query_and_heal_live_modifiers_win32,
    resolve_live_modifier_keys, should_reclaim_modal_focus_on_deactivate,
};
pub use history::{
    AUTO_APPLY_LAST_REGION_CONFIG_KEY, CaptureRegionEntry, CaptureRegionHistory,
    REGION_HISTORY_ITEMS_CONFIG_KEY, REGION_HISTORY_LIMIT_CONFIG_KEY,
};
#[cfg(feature = "full")]
pub use history::{CaptureHistory, CaptureHistoryEntry, CaptureHistoryMetadata};
#[cfg(feature = "full")]
pub use history_codec::{
    decode_image_file_to_image_buf, decode_png_bytes_to_image_buf, encode_image_buf_to_png,
};
pub use module::CaptureGrabFeatureModule;
pub use multi_monitor::{
    AlphaModeKind, CAPTURE_ELEMENT_REFINED_MSG, CAPTURE_OVERLAY_RENDERER_CONFIG_KEY,
    CaptureFrameVisualBounds, CaptureFreezeMonitorSlice, CaptureMonitorViewportSpec,
    CaptureMultiMonitorPlan, CaptureOverlayRendererPreference, CaptureViewportDirtyPlan,
    CompositionSwapChainSpec, PhysicalMonitorArea, PointerCoalesceDecision, PointerCoalescer,
    SoftwareFallbackRebuildPlan, SwapEffectKind, WS_EX_LAYERED_FLAG,
    WS_EX_NOREDIRECTIONBITMAP_FLAG, WS_EX_TOOLWINDOW_FLAG, WS_EX_TOPMOST_FLAG,
    build_capture_monitor_viewports, build_dcomp_swap_chain_spec, build_freeze_capture_slices,
    can_use_partial_present1, compute_dead_void_ratio, compute_per_monitor_dirty_plans,
    plan_dcomp_software_fallback_rebuild, resolve_capture_overlay_ex_style,
    resolve_d2d_alpha_mode_for_swap_chain, resolve_frame_pacing_interval_ms,
    resolve_monitor_work_for_point_with_rects, resolve_monitor_work_for_rect_with_rects,
    resolve_remaining_pacing_delay_ms, resolve_transparent_overlay_ex_style,
    select_monitor_for_point_physical, select_monitor_for_rect_physical,
    should_defer_invalidate_for_pacing, should_wait_for_frame_latency_before_present,
    translate_logical_to_screen, translate_screen_to_logical,
    translate_viewport_client_to_logical,
};
#[cfg(feature = "full")]
pub use multi_monitor::{
    HostFramePresentReport, MultiMonitorOverlayHost, MultiMonitorViewportRuntime,
};
pub use selection::{
    ASPECT_RATIO_POPUP_DISPLAY_ORDER, AspectRatioPreset, CaptureFilenameTemplate,
    DEFAULT_CAPTURE_FILENAME_TEMPLATE, FilenameLocalTime, FilenameTemplateContext, HitArea,
    aspect_ratio_short_label, clamp_point_to_bounds, clamp_rect_to_virtual_bounds,
    compute_selection_rect_for_aspect_ratio, pan_selection_endpoints_clamped,
    resolve_adjusted_selection_rect, resolve_aspect_ratio_value, resolve_constrained_drag_end,
    should_pan_selection_during_drag, swap_aspect_ratio_preset,
};
#[cfg(feature = "full")]
pub use traits::{
    NoopOverlayInputHandler, NoopOverlaySceneRenderer, OverlayInputEvent, OverlayInputHandler,
    OverlayInputOutcome, OverlayRenderOutput, OverlaySceneContext, OverlaySceneRenderer,
};
