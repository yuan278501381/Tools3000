//! `t3k-ocr` — Tools3000 Phase 5 纯 Rust 2024 OCR、条码/二维码与多引擎翻译引擎。
//!
//! 物理故障域隔离架构（方案 A+）：
//! - 彻底清除 OpenCV 与 ZXing-cpp，零 C++ 工具链依赖，原生兼容 x64 与 ARM64 (`aarch64-pc-windows-msvc`)；
//! - 主宿主默认仅编译 `features = ["client", "ui"]`（0 链接 `onnxruntime`）；
//! - 独立短命进程 `Tools3000_MediaWorker.exe` 按需编译 `features = ["worker-ort"]`，
//!   运行期经 `LoadLibraryExW(LOAD_LIBRARY_SEARCH_APPLICATION_DIR)` 动态加载 `onnxruntime.dll`，冷启 0 预载。

pub mod engines;
pub mod ipc;
pub mod module;
pub mod policy;
pub mod types;
#[cfg(feature = "ui")]
pub mod ui;

pub use engines::barcode::{detect_barcodes, detect_barcodes_cancellable, generate_qr_code_image};
#[cfg(feature = "worker-ort")]
pub use engines::deep_ocr_session::{
    DeepOcrBackendKind, DeepOcrPageOutput, DeepOcrSession, OcrModelPack, OcrScriptPack,
    OnnxModelProtoSummary, RecBatchPreprocessOutput, build_ctc_vocab_with_blank,
    clamp_onnx_ir_version, compute_det_resize_dims_32_aligned, compute_rec_scaled_width_48,
    decode_ctc_greedy_line, discover_ocr_model_pack, extract_embedded_character_dict_from_onnx,
    inspect_onnx_model_proto, load_dictionary_file, load_ocr_dictionary,
    normalize_script_language, preprocess_cls_bgr_nchw_f32, preprocess_det_bgr_bucket_nchw_f32,
    preprocess_det_bgr_nchw_f32, preprocess_rec_batch_bgr_nchw_f32,
    preprocess_rec_batch_bgr_nchw_f32_fixed_width, rotate_image_180,
};
pub use engines::deep_postprocess::{
    Homography3x3, WarpedQuadCrop, analyze_det_probability_map, apply_homography,
    build_synthetic_ocr_canary_image, decode_ctc_greedy, order_quad_points_clockwise,
    postprocess_db_map, project_char_spans_to_image, select_server_refine_candidates,
    should_route_line_to_server_refine, solve_homography, validate_det_probe_probability_map,
    validate_rec_probe_decoded_output, warp_perspective_quad,
};
#[cfg(feature = "worker-ort")]
pub use engines::ort_runtime::{
    CanarySelfTestReport, DynamicOrtRuntime, ExecutionMode, GraphOptimizationLevel,
    ORT_API_VERSION_MIN, ORT_DEFAULT_DLL_NAME, ORT_DML_PROVIDER_DLL_NAME,
    OnnxTensorElementDataType, OrtAllocator, OrtAllocatorType, OrtApiBase, OrtApiV16, OrtEnv,
    OrtEnvGuard, OrtErrorCode, OrtLoggingLevel, OrtMemType, OrtMemoryInfo, OrtMemoryInfoGuard,
    OrtModelMetadata, OrtModelMetadataGuard, OrtSession, OrtSessionGuard, OrtSessionOptions,
    OrtSessionOptionsGuard, OrtStatus, OrtTensorTypeAndShapeInfo, OrtTensorTypeAndShapeInfoGuard,
    OrtValue, OrtValueGuard, is_valid_onnx_buffer, is_valid_pe_dll_file, run_canary_self_test,
};
pub use engines::preprocess::{
    OcrPreprocessReport, enhance_local_dark_bands_for_ocr, isolate_code_gutter_for_ocr,
    preprocess_image_for_ocr, suppress_diagonal_watermark_for_ocr, suppress_red_stamp_for_ocr,
};
pub use engines::tile_detector::{
    DEFAULT_DET_MAX_SIDE_LEN, DeepOcrTileDetector, DeepOcrTilePlan, DeepOcrVerticalTile,
    dedup_tiled_detections,
};
pub use engines::winrt_ocr::{
    WinRtOcrCapabilities, WindowsOcrScalePlan, apply_clahe_gray8, enhance_image_for_recognition,
    is_dark_background_image, plan_windows_ocr_scaling, recognize_with_windows_ocr,
    winrt_ocr_capabilities,
};
pub use ipc::protocol::{
    OcrWorkerIdleSchedule, OcrWorkerResponse, PROTOCOL_MAGIC, PROTOCOL_VERSION, RecognizeMeta,
    RequestHeader, SetConfigPayload, StageEventFrame, WorkerCommand,
    build_scoped_ocr_worker_pipe_name, compute_ocr_worker_idle_schedule,
    read_ocr_results_with_stages, read_recognize_meta, read_request_header, read_set_config,
    resolve_adaptive_ocr_worker_idle_seconds, resolve_adaptive_ocr_worker_soft_trim_seconds,
    resolve_backend_adjusted_ocr_worker_idle_seconds, resolve_effective_ocr_worker_idle_seconds,
    resolve_policy_adjusted_ocr_worker_idle_seconds, write_ocr_results, write_recognize_meta,
    write_request_header, write_set_config, write_stage_event, write_stage_heartbeat,
};
pub use module::{OCR_MODULE_ID, OcrTranslateModule};
pub use policy::compute::{
    DBNET_DET_BUCKETS, DetBucketLruTracker, DetCanvasBucket, RuntimeZeroQuadAction,
    SAFE_CPU_COOLDOWN_SECONDS, SVTR_DML_REC_BUCKETS, SafeCpuCooldownLatch, SvtrRecBucket,
    WinMlSessionRole, assign_strips_to_svtr_buckets, evaluate_runtime_zero_quad_guard,
    has_strong_text_like_edge_contrast, is_degenerate_constant_det_prob_map,
    is_gpu_probe_slow_candidate, is_pathologically_slow_gpu_inference,
    select_det_canvas_bucket, select_directml_lru_eviction_slot, select_svtr_rec_bucket_index,
    should_close_winml_model_on_session_creation, should_demote_slow_gpu_by_benchmark,
};
pub use policy::dedup::{
    are_char_boxes_spatially_overlapping, deduplicate_cross_block_overlaps,
};
pub use policy::geometry::{
    InitialWindowRectInput, OcrCapturePresentation, OcrGeometryDelta, OcrPresentationPolicy,
    OcrResultGeometryPolicy, OcrResultPlacementMode, TransientCloseConfig, TransientClosePolicy,
    TransientDoubleClickMode, TransientDoubleClickOutcome, TransientMiddleClickMode,
    TransientMiddleClickOutcome, TransientShortcutBinding, TranslateCapturePresentation,
};
pub use policy::homoglyph::{
    HomoglyphCorrectionStats, PaddedWindowsOcrImage, SampledBackground,
    correct_line_ascii_homoglyphs, estimate_region_background_color,
    measure_glyph_vertical_centroid_norm, pad_image_for_windows_ocr,
};
pub use policy::layout_xycut::{
    assemble_lines_with_xycut, assemble_recognized_blocks_with_layout,
    order_text_blocks_with_xycut, should_seamless_join_soft_wrapped_line,
    split_into_atomic_blocks,
};
pub use policy::paragraph_merge::{
    MergedTextOutput, OcrLineBreakMode, OcrPageText, OcrTextSource,
    align_raw_text_with_ocr_lines, collect_ocr_page_text, format_layout_for_line_break_mode,
    format_ocr_text_for_clipboard, format_text_for_line_break_mode, is_ocr_body,
    smart_merge_paragraphs_text, smart_merge_paragraphs_with_layout,
};
pub use policy::probe_cache::{
    OcrGpuProbeCacheRecord, OcrGpuProbeSignatureInput, OcrProbeCache,
};
pub use policy::table::{
    OcrTableGrid, build_cf_html_clipboard_payload, escape_html, has_table_structure,
    reconstruct_table,
};
pub use policy::translate_policy::{
    MultiEngineDispatcher, MultiEngineTranslateResult, SUPPORTED_PROFILE_KINDS,
    SingleEngineTranslateResult, TranslationExecutor, TranslationProfile, TranslationProviderKind,
    TranslationSettings, build_isolated_settings_for_profile, canonicalize_language_code,
    is_keyless_public_openai_url, is_loopback_http_url, is_supported_profile_kind,
    is_supported_provider_id, mask_api_key_for_ui, merge_profiles_from_ui_json,
    normalize_profile_kind, parse_glossary_entries, protect_secret_dpapi,
    resolve_effective_target_language, resolve_multi_engine_effective_target_language,
    sanitize_compare_engines, sanitize_profile_for_storage, serialize_profiles_for_ui_json,
    unprotect_secret_dpapi,
};
pub use types::{
    CtcDecodeOutput, CtcDecodedChar, DbDetectedQuad, DeepOcrRunStats, DetProbMapDiagnostics,
    FloatRect, OcrEngineSource, OcrError, OcrImage, OcrPageExtraction, OcrPixelFormat, OcrQrResult,
    OcrRecognitionStage, OcrResult, OcrWordToken, PixelRect, Point2f,
    build_proportional_char_boxes, compute_tight_box, count_utf8_codepoints, split_utf8_codepoints,
};
#[cfg(feature = "ui")]
pub use ui::result_window::{
    LoadingSessionGuard, OcrCanvasImageMetrics, OcrCanvasZoomBarLayout, OcrInPlaceStyle,
    OcrPanBounds, OcrResultViewMath, OcrThemePalette, OcrViewMode, WindowChromeButton,
    WindowChromeButtonsLayout, resolve_ocr_theme_palette_for, verify_high_contrast_wcag_aaa,
};
#[cfg(feature = "ui")]
pub use ui::transient_overlay::{
    CreateOverlayParams, OverlayInputAction, PromotionCallback, PromotionSnapshot,
    TransientOverlayCallbacks, TransientOverlayCoordinator, TransientOverlayInstance,
    TransientOverlayMode, WINDOW_EDGE_DRAG_BAND_DIP, WindowDragQuery, should_start_window_drag_at,
};
#[cfg(feature = "ui")]
pub use ui::workbench_doc::{
    DocumentEditOutcome, DocumentRow, DocumentSnapshot, DocumentTextPos,
    OcrTextPaneTranslationState, OcrWorkbenchDocument,
};
