//! `t3k-overlays` — Tools3000 纯 Rust 2024 系统原生浮层全家桶与宿主自愈引擎。
//!
//! 覆盖全部原 `src/ui/` 原生浮层、交互门控与恢复策略：
//! - `toast`: `ToastStyle` / `ToastOverlay` / `PasteQueueOverlay` / `QuickRegionMarqueeOverlay`；
//! - `spotlight`: `SpotlightOverlay`（`vw-1/vh-1` 专注助手避让 + `#554` 模态截屏键盘静默）；
//! - `cinema_zoom`: `CinemaZoomEngine` + `CinemaZoomInputPolicy`（双轨对齐 + XOR 光标提取 + 惰性 `Magnification.dll`）；
//! - `screen_annotator`: `ScreenAnnotatorOverlay`（8 大矢量工具、文本编辑、激光笔淡出与缩放桥接）；
//! - `quick_translate`: `SelectionTranslatePolicy` / `SelectionTranslateTrigger` / `QuickTranslatePopup` / `InPlaceTextReplacer`；
//! - `quicklook_host`: `QuickLookLayout` / `QuickLookNavigation` / `QuickLookExplorerSync` / `ExplorerTypeToSearchBridge` + `SafePath` 云/离线徽标；
//! - `hung_recovery`: `HungHostRecoveryPolicy`（3000ms 宽限 + 15000ms 冷却 + 两阶段无阻塞探活）；
//! - `file_locksmith` & `todo_reminder`: 惰性 `rstrtmgr.dll` 占用扫描与跨虚拟桌面待办提醒浮卡调度；
//! - `module`: `OverlaysFeatureModule` (`FeatureModule` 实现)。

pub mod cinema_zoom;
pub mod file_locksmith;
pub mod hung_recovery;
pub mod module;
pub mod quick_translate;
pub mod quicklook_host;
pub mod screen_annotator;
pub mod spotlight;
#[cfg(feature = "full")]
pub mod toast;
pub mod todo_reminder;

pub use cinema_zoom::{
    CinemaZoomConfig, CinemaZoomEngine, CinemaZoomInputPolicy, CinemaZoomInputTrack,
    CinemaZoomPhase, CursorPixelExtractionResult, InputTrackDecision, InputTransformRects,
    MagnificationApi, SpringState, ViewportOrigin, VirtualCursorDrawRect,
};
pub use file_locksmith::{
    FileLockProcessInfo, FileLockScanResult, LockProcessRisk, can_terminate_process_safely,
    classify_process_risk, normalize_win_path_lower, nt_path_matches_target,
    scan_target_locks_via_restart_manager,
};
pub use hung_recovery::{
    HungHostRecoveryPolicy, PROBE_TIMEOUT_MS, RECOVERY_COOLDOWN_MS, STARTUP_GRACE_MS,
    TopWindowCandidate, evaluate_two_stage_hung_probe, is_interactive_window_reveal_command,
    is_system_auxiliary_window_class, probe_process_has_hung_top_window,
    should_inspect_top_window_candidate,
};
pub use module::OverlaysFeatureModule;
pub use quick_translate::{
    FocusFingerprint, InPlaceReplaceOutcome, InPlaceTextReplacer, LanguagePair,
    QuickTranslateHitButton, QuickTranslatePopup, QuickTranslatePopupState,
    SelectionContextSnapshot, SelectionGateDecision, SelectionGateInput,
    SelectionGateRejectReason, SelectionTranslatePolicy, SelectionTranslateTrigger,
    SelectionTriggerKind, TextSelectionProbeState,
};
pub use quicklook_host::{
    ExplorerRootKind, ExplorerTypeToSearchBridge, MAX_ENUMERATED_SIBLINGS,
    QuickLookExplorerSync, QuickLookHtmlResourceResolution, QuickLookLayout, QuickLookNavigation,
    QuickLookPreviewPayload, QuickLookSemanticBadge, QuickLookSiblingItem,
    QuickLookWindowRectSpec, SANDBOXED_HTML_CSP_HEADER, detect_quicklook_file_type,
    format_file_size_human, probe_and_build_preview_payload, resolve_preview_payload_from_probe,
};
pub use screen_annotator::{
    ANNOTATOR_COLOR_PALETTE, AnnotatorArrowGeometry, AnnotatorColorPreset, AnnotatorCubicSegment,
    AnnotatorHistoryDocument, AnnotatorMode, AnnotatorPoint, AnnotatorStroke, AnnotatorTextEditor,
    AnnotatorTool, CompositionDisplaySnapshot, ScreenAnnotatorOverlay, ScreenAnnotatorSettings,
    ToggleTransitionDecision, ZOOM_LASER_FADE_MS, ZOOM_LASER_HOLD_MS, ZoomLaserStroke,
    build_catmull_rom_cubic_segments, compute_arrow_geometry,
    compute_canvas_ex_style_for_passthrough, compute_focus_assist_safe_canvas_rect,
    compute_pressure_stroke_width, compute_stroke_bounds, compute_zoom_compensated_stroke_width,
    compute_zoom_laser_stroke_opacity, constrain_shape_endpoint, hit_test_stroke_point,
    hit_test_stroke_segment, resolve_annotator_toggle_transition,
    resolve_high_contrast_outline_color, should_exit_passthrough_on_double_escape,
};
pub use spotlight::{
    ClickRipple, CtrlDoubleTapState, DEFAULT_MAX_TEXTURE_DIM, FL10_MAX_TEXTURE_DIM,
    FourRectClipLayout, SpotlightAnimState, SpotlightKeyboardOutcome, SpotlightOverlay,
    SpotlightSettings, TrailParticle, TrailParticleKind, ViewportBounds,
    apply_spatial_hysteresis_viewport, compute_four_rect_clip_geometry,
    compute_fullscreen_avoidance_bounds, hsl_to_rgb,
    should_suppress_spotlight_keyboard_callback,
};
#[cfg(feature = "full")]
pub use spotlight::resolve_spotlight_color;
#[cfg(feature = "full")]
pub use toast::{
    MouseDragButton, ParsedMouseDragTrigger, PasteQueueButtonId, PasteQueueLayoutMetrics,
    PasteQueueOverlay, PasteQueueSnapshot, QuickRegionMarqueeGeometry, QuickRegionMarqueeOverlay,
    RegionDragAction, RegionDragModifierSnapshot, RegionDragRule, RegionDragState,
    RegionDragStepResult, RegionDragTriggerMachine, RegionMouseEventKind, ToastAnimPhase,
    ToastGlassPalette, ToastOverlay, ToastStyle, parse_mouse_drag_trigger,
};
pub use todo_reminder::{
    TodoDueReminder, TodoReminderCardPlacement, TodoReminderScheduler,
    VirtualDesktopMigrationPlan, parse_reminder_epoch_ms, parse_reminder_epoch_ms_with_offset,
    scan_due_reminders,
};
