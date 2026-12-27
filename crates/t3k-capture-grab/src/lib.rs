//! `t3k-capture-grab` — Tools3000 纯 Rust 2024 多屏 DirectComposition 硬件采图、纯 Rust 视觉边缘吸附与覆盖层宿主底座。
//!
//! 零 OpenCV、零循环依赖（经 `traits::OverlaySceneRenderer` / `OverlayInputHandler` 向后续 `t3k-capture-markup` 开放）：
//! - `backend`: `CaptureBackend` Trait、DXGI/WGC/Per-Monitor GDI 切片、HDR FP16/PQ10 色调映射与 `Arc<ImageBuf>` 零拷贝冻结帧租约；
//! - `element_detector`: `WindowElementDetector` 分层命中、纯 Rust 3x3 Sobel/Canny + 形态学闭运算边缘吸附、`#488` 10/16 DIP 施密特滞回与真实标题栏判定、260ms 防缓存毒化与多屏覆盖层自排除；
//! - `multi_monitor` & `dirty_bounds`: `#501` DirectComposition 多屏硬件管线 (`WS_EX_NOREDIRECTIONBITMAP` / `FLIP_SEQUENTIAL` / `can_use_partial_present1` / 软件回退重建)、WinServer 2019 脏区并集 SSOT (`for_each_active_popup_rect` / `for_each_active_overlay_rect` + 38 DIP 阴影外扩 + `EndDraw()` 二次采集并集)、WARP 工具栏拖动静帧预烘焙与 1000Hz 指针合批；
//! - `focus_policy` & `selection` & `history`: `#554` 修饰键自愈与模态焦点恢复、负坐标多屏选区几何与文件名模板、`CaptureHistory` / `CaptureRegionHistory`；
//! - `traits`: 依赖倒置渲染/输入扩展接口；
//! - `module`: `CaptureGrabFeatureModule` (`FeatureModule` 实现)。

pub mod backend;
pub mod capture_state;
pub mod dirty_bounds;
pub mod element_detector;
pub mod focus_policy;
pub mod history;
pub mod module;
pub mod multi_monitor;
pub mod selection;
pub mod traits;

pub use backend::{
    CapturableWindowInfo, CaptureBackend, CaptureBackendError, CaptureBackendInfo,
    CaptureBackendKind, CapturePixelFormat, CaptureRegion, DxgiDuplicationBackend,
    FrozenFrameLease, HdrDisplayInfo, HdrSurfaceFormat, LetterboxRect, PerMonitorGdiBackend,
    SyntheticMemoryBackend, WgcWindowCaptureBackend, blit_slice_into_virtual_canvas,
    compose_per_monitor_slices, compute_window_letterbox_rect, is_capturable_top_level_window_meta,
    is_synthetic_memory_backend_id, is_wgc_window_capture_supported,
    select_capture_backend_preference, tone_map_hdr_fp16_surface, tone_map_hdr_pq10_surface,
};
pub use capture_state::{
    CaptureDeliveryPolicy, CaptureRecordSetupModel, CaptureSessionController,
    CaptureSessionVariant, HistoryRecallSessionState, LiveScreenshotSessionState,
    LongCanvasViewState, ModelessPinEditSessionState, RecordRegionSessionState,
    RecordTargetKind, RecordingDeliveryPlan,
};
pub use dirty_bounds::{
    ActivePopupOverlayState, BeautyShellFingerprint, CaptureOverlaySceneState,
    OverlayLifecycleState, OverlayModeKind, ToolbarDragSceneCache, ToolbarDragSceneCacheKey,
    build_toolbar_drag_scene_cache_key, can_use_toolbar_drag_scene_cache,
    can_use_toolbar_drag_scene_cache_for_state, collect_dynamic_hud_bounds,
    glass_shadow_padding_dips, is_toolbar_drag_scene_cache_valid, merge_visual_bounds,
    should_use_fast_glass_mode,
};
pub use element_detector::{
    ASYNC_REFINE_AWAIT_FALLBACK_MS, ASYNC_REFINE_IN_FLIGHT_MAX_WAIT_MS, AsyncRefinedHierarchyResult,
    CAPTURE_OVERLAY_CLASS_NAME, DetectedCandidateKind, DetectedElementCandidate,
    ElementDetectGranularity, FrozenPointCacheKey, FrozenPointDetectionCache,
    ResolvedHierarchyTarget, SCROLL_CAPTURE_OVERLAY_CLASS_NAME, TopWindowSnapshot,
    WINDOW_FRAME_EDGE_MAGNET_ENTER_DIP, WINDOW_FRAME_EDGE_MAGNET_EXIT_DIP,
    WINDOW_FRAME_OUTER_SLOP_DIP, WindowElementDetector, compute_rect_iou,
    compute_sobel_canny_edges_3x3, detect_visual_card_region_at_point, distance_outside_rect_px,
    is_eligible_for_window_frame_outer_slop, is_fragment_candidate_for_standard_mode,
    is_point_in_window_frame_edge_band, is_point_in_window_frame_outer_slop,
    is_point_in_window_non_client_gap, is_self_capture_overlay_class,
    is_within_detection_spatial_deadzone, morphological_close_3x3, morphological_dilate_3x3,
    morphological_erode_3x3, normalize_element_hierarchy_with_policy,
    resolve_default_hierarchy_index_base, resolve_hierarchy_selection_target,
    resolve_window_frame_edge_magnet_dip, scale_window_frame_band_px,
    should_cache_async_refine_result, should_exclude_overlay_window,
    should_prefer_window_frame_by_default, snap_browser_uia_rect_to_frozen_edges,
    uia_control_type,
};
pub use focus_policy::{
    CaptureNormalizedModifiers, CaptureOverlayFocusPolicy, CaptureRawModifierState,
    CaptureShortcutAction, ModalFocusRecoveryContext, UnlockPulseKind,
    evaluate_core_capture_shortcut, query_and_heal_live_modifiers_win32,
    resolve_live_modifier_keys, should_reclaim_modal_focus_on_deactivate,
};
pub use history::{
    CaptureHistory, CaptureHistoryEntry, CaptureHistoryMetadata, CaptureRegionEntry,
    CaptureRegionHistory,
};
pub use module::CaptureGrabFeatureModule;
pub use multi_monitor::{
    AlphaModeKind, CAPTURE_OVERLAY_RENDERER_CONFIG_KEY, CaptureFrameVisualBounds,
    CaptureFreezeMonitorSlice, CaptureMonitorViewportSpec, CaptureMultiMonitorPlan,
    CaptureOverlayRendererPreference, CaptureViewportDirtyPlan, CompositionSwapChainSpec,
    HostFramePresentReport, MultiMonitorOverlayHost, MultiMonitorViewportRuntime,
    PointerCoalesceDecision, PointerCoalescer, SoftwareFallbackRebuildPlan, SwapEffectKind,
    WS_EX_LAYERED_FLAG, WS_EX_NOREDIRECTIONBITMAP_FLAG, WS_EX_TOOLWINDOW_FLAG,
    WS_EX_TOPMOST_FLAG, build_capture_monitor_viewports, build_dcomp_swap_chain_spec,
    build_freeze_capture_slices, can_use_partial_present1, compute_dead_void_ratio,
    compute_per_monitor_dirty_plans, plan_dcomp_software_fallback_rebuild,
    resolve_capture_overlay_ex_style, resolve_d2d_alpha_mode_for_swap_chain,
    resolve_frame_pacing_interval_ms, resolve_remaining_pacing_delay_ms,
    resolve_transparent_overlay_ex_style, should_defer_invalidate_for_pacing,
    should_wait_for_frame_latency_before_present, translate_logical_to_screen,
    translate_screen_to_logical, translate_viewport_client_to_logical,
};
pub use selection::{
    ASPECT_RATIO_POPUP_DISPLAY_ORDER, AspectRatioPreset, CaptureFilenameTemplate,
    DEFAULT_CAPTURE_FILENAME_TEMPLATE, FilenameLocalTime, FilenameTemplateContext, HitArea,
    aspect_ratio_short_label, clamp_point_to_bounds, clamp_rect_to_virtual_bounds,
    compute_selection_rect_for_aspect_ratio, pan_selection_endpoints_clamped,
    resolve_adjusted_selection_rect, resolve_aspect_ratio_value, resolve_constrained_drag_end,
    should_pan_selection_during_drag, swap_aspect_ratio_preset,
};
pub use traits::{
    NoopOverlayInputHandler, NoopOverlaySceneRenderer, OverlayInputEvent, OverlayInputHandler,
    OverlayInputOutcome, OverlayRenderOutput, OverlaySceneContext, OverlaySceneRenderer,
};
