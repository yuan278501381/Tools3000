//! `t3k-system` — Tools3000 核心系统基础设施层。
//!
//! 依赖边界：仅依赖 `t3k-isolation` 与 `t3k-logging` 以及微软最新 `windows 0.101.0` /
//! `windows-version 0.101.0` / `windows-registry 0.101.0`，严禁静态预载重型图形/COM DLL，
//! 严禁在热路径调用 `trimWorkingSet`。

pub mod audit;
pub mod auto_theme;
pub mod autostart_policy;
pub mod capabilities;
pub mod constants;
pub mod data_dir_migration;
pub mod dpapi;
pub mod events;
pub mod external_window_lease;
pub mod fs_atomic;
pub mod game_policy;
pub mod geom_types;
pub mod gpo_registry;
pub mod lnk_parser;
pub mod memory;
pub mod password_guard;
pub mod paths;
pub mod power_policy;
pub mod resource_profile;
pub mod safe_path;
pub mod shell_integration;
pub mod shutdown;
pub mod stats;
pub mod virtual_desktop;

pub use audit::{
    AuditLogger, AuditLoggerConfig, AuditRecord, format_unix_millis_utc, format_utc_now_iso8601,
};
pub use auto_theme::{
    AutoThemeCityPreset, AutoThemeConfig, AutoThemeLocalDateTime, AutoThemeMode,
    AutoThemePreEnableSnapshot, AutoThemeScheduleEvaluation, AutoThemeScope,
    BUILTIN_AUTO_THEME_CITY_PRESETS, PolarState, SunTimesResult, SystemThemeProbe,
    ThemeRestorePlan, compute_local_sun_times, compute_theme_restore_plan,
    evaluate_auto_theme_schedule, evaluate_desired_dark_for_minutes, find_auto_theme_city_preset,
    format_auto_theme_hh_mm, is_auto_theme_dry_run_enabled_with,
    is_auto_theme_dry_run_env_enabled, parse_auto_theme_hh_mm, probe_windows_personalize_theme,
    wrap_minute_of_day,
};
pub use capabilities::{
    AutoThemeSnapshotState, BackdropTier, ColorTier, GpuAdapterHint, HubListenerId,
    RawRuntimeEnvironment, RenderTier, RuntimeCapabilitiesHub, RuntimeCapabilitiesSnapshot,
    RuntimeChaosOverrides, SurfaceMaterialKind, VisualThemeInput, VisualThemeSnapshot,
    clamp_text_scale_factor, parse_env_bool, parse_env_text_scale, probe_raw_runtime_environment,
    resolve_runtime_capabilities,
};
pub use dpapi::{decode_base64, dpapi_protect, dpapi_unprotect, encode_base64};
pub use events::{EventBus, ScopedSubscription, SubscriptionId};
pub use external_window_lease::{
    EXTERNAL_WINDOW_LEASE_FILENAME, ExternalWindowLeaseRecord, ExternalWindowLeaseStore,
    ExternalWindowMutationKind, HwndProcessIdentity, SharedExternalWindowLeaseStore,
    capture_hwnd_process_identity, is_hwnd_currently_topmost, is_hwnd_process_identity_alive,
    safe_release_external_topmost_hwnd, safe_restore_external_hidden_hwnd,
    safe_restore_external_opacity_hwnd,
};
pub use gpo_registry::{
    RegistryGpoLayers, normalize_gpo_value_to_pointer, read_windows_gpo_policy_layers,
};
pub use password_guard::{
    CREDENTIAL_WINDOW_CLASSES, KNOWN_PASSWORD_MANAGER_PROCESSES, SensitiveFieldContext,
    SensitiveFieldReason, SensitiveFieldVerdict, evaluate_sensitive_password_field,
    is_credential_window_class, is_input_desktop_secure_desktop, is_known_password_manager_process,
    probe_foreground_sensitive_context,
};
pub use fs_atomic::{
    atomic_write_bytes, atomic_write_str, ensure_directory_safe_no_reparse,
    is_path_on_rotational_disk, path_contains_reparse_point,
};
pub use game_policy::{
    GameDetectionInput, GameMatchReason, RectPx, evaluate_game_runtime_policy,
    is_classic_or_indie_game_process_name, is_cursor_clipped_inside_window,
    is_dedicated_game_runtime_module_name, is_dedicated_windowed_game_class_name,
    is_explicit_game_process_name, is_explicit_platform_launcher_or_utility_process_name,
    is_game_library_executable_path, is_launcher_or_helper_suffix_process_name,
    is_non_game_launcher_directory_path, is_non_game_launcher_or_utility_process_name,
};
pub use paths::{
    DataDirResolveInput, DataDirSource, KNOWN_DATA_ENTRIES, ResolvedDataDir,
    is_known_tools3000_data_entry, is_local_drive_subdirectory, is_unc_or_device_path,
    read_configured_custom_data_dir_from_registry, read_portable_compat_custom_data_dir_txt,
    resolve_app_data_directory, resolve_data_dir_with_probe, trim_path_text,
    validate_and_probe_custom_data_dir,
};
pub use data_dir_migration::{
    DataDirInspectInput, DataDirInspectResult, DataDirMigrationJob, DataDirMigrationResult,
    MigrationPhase, clear_custom_data_dir_pointer, default_result_file_path,
    execute_migration_job, inspect_target as inspect_data_dir_target,
    read_custom_data_dir_pointer, read_job_file as read_migration_job_file,
    read_result_file as read_migration_result_file, run_cold_migration_job,
    write_custom_data_dir_pointer, write_job_file as write_migration_job_file,
    write_result_file as write_migration_result_file,
};
pub use lnk_parser::{
    LnkMetadata, LnkParseOptions, expand_env_vars, parse_lnk_bytes, parse_lnk_file,
    resolve_local_lnk_target, resolve_local_lnk_target_dir,
};
pub use memory::{
    ProcessMemorySample, QuietIdleWatermarkGuard, close_low_memory_notification,
    compact_process_heaps, create_low_memory_notification, is_system_drive_rotational,
    query_low_memory_notification, reset_trim_throttle_for_testing, sample_process_cpu_percent,
    sample_process_memory_counters, should_evict_working_set_to_pagefile,
    should_trim_descendant_process, trim_working_set_guarded,
};
pub use resource_profile::{
    AdaptiveResourceBudgets, DiskAwarePopupPolicy, DiskAwarePrewarmMode, GpuAdapterClass,
    HostHardwareSnapshot, InpaintExecutionPlan, MemoryTier, ResourceGovernanceConstants,
    ResourceProfileSnapshot, StorageMediaKind, apply_sandbox_ram_simulation_with_lookup,
    build_resource_profile_snapshot, classify_memory_tier, compute_adaptive_resource_budgets,
    default_gpui_memory_policy_id, normalize_gpui_memory_policy_id,
    overlay_compositor_idle_release_ms, resolve_disk_aware_popup_policy,
    resolve_inpaint_execution_plan, resolve_policy_adjusted_ocr_worker_idle_seconds,
};
pub use t3k_isolation::query_current_process_user_sid;
pub use shell_integration::{
    ALL_SHELL_ACTIONS, ALL_SHELL_SCOPES, PICASA_MANAGED_EXTENSIONS, PICASA_PROG_ID,
    PicasaAssociationReport, ShellContextAction, ShellContextConfig, ShellIntegrationManager,
    ShellMenuScope, ShellPlannedVerb, ShellScopeMenuPlan, ShellSyncReport,
};
pub use virtual_desktop::{
    DEFAULT_VIRTUAL_DESKTOPS_REG_BASE, VDM_INTERNAL_CANDIDATES, VdmInternalCandidate,
    VirtualDesktopController, VirtualDesktopMigrationDecision, VirtualDesktopSwitchPlan,
    VirtualDesktopTopologySnapshot, format_guid_braced, guid_from_le_bytes, guid_to_le_bytes,
};
pub use power_policy::{
    CONSOLE_DISPLAY_STATE_DIMMED, CONSOLE_DISPLAY_STATE_OFF, CONSOLE_DISPLAY_STATE_ON,
    InputIsolationOutcome, PBT_APM_POWER_STATUS_CHANGE, PBT_APM_RESUME_AUTOMATIC,
    PBT_APM_RESUME_CRITICAL, PBT_APM_RESUME_SUSPEND, PBT_APM_SUSPEND, PBT_POWER_SETTING_CHANGE,
    WTS_CONSOLE_CONNECT, WTS_CONSOLE_DISCONNECT, WTS_REMOTE_CONNECT, WTS_REMOTE_DISCONNECT,
    WTS_SESSION_CREATE, WTS_SESSION_LOCK, WTS_SESSION_LOGOFF, WTS_SESSION_LOGON,
    WTS_SESSION_REMOTE_CONTROL, WTS_SESSION_TERMINATE, WTS_SESSION_UNLOCK,
    console_display_state_clears_suspend, console_display_state_dismisses_transient_ui,
    handle_power_changed_isolation, handle_session_changed_isolation, is_power_resume_event,
    is_power_state_transition_event, is_power_suspend_event, is_session_departure_event,
    is_session_return_event, power_suspended_transition, session_locked_transition,
    should_broadcast_power_interruption, should_broadcast_session_interruption,
    should_cancel_transient_ui_on_session_change, should_emergency_flush_input_on_power_event,
    should_flush_input_on_power_event, should_flush_input_on_session_change,
};
pub use safe_path::{
    CircuitBreakerConfig, CircuitState, NetworkPathCircuitBreaker, PathMediaClass, ProbeStatus,
    SafePathProbeResult, SafeProbeOptions, SimulatedSlowPathRule, classify_path_media,
    default_monotonic_clock_ms, extract_drive_letter, extract_network_scope_key,
    has_valid_unc_share_syntax, invalidate_drive_type_cache, invalidate_mapped_drive_cache,
    is_cloud_placeholder_attributes, is_network_offline_win32_error, is_network_or_remote_media,
    is_safe_to_read_file_content_attributes, is_unc_path, is_wsl_path,
    parse_simulated_slow_path_spec, probe_path_safe, read_remembered_mapped_drive_remote_unc,
    reload_simulated_slow_path_from_env, rewrite_mapped_drive_to_unc,
    try_resolve_elevated_mapped_drive_unc,
};
pub use shutdown::{
    FastShutdownCallbacks, FastShutdownReport, ProcessShutdownCoordinator, ShutdownState,
};
pub use autostart_policy::{AutoStartPolicy, AutoStartTargetDecision};
pub use geom_types::{
    ColorF, ImageBuf, ImageLease, MAX_SAFE_IMAGE_DIM, MonitorWorkArea, PixelFormat, PointF,
    RectF, RectI, SizeF, convert_format, premultiply_bgra_pixel, rgb_to_luma_u8,
    unpremultiply_bgra_pixel,
};
pub use stats::{
    AtomicInputStats, KeyPressRepeatFilter, StatsDeltaSnapshot, WHITELISTED_FEATURE_USAGE_CODES,
    decode_feature_usage_mask, find_whitelisted_feature_index, is_whitelisted_feature_usage_code,
};
