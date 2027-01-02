pub mod capabilities;
pub mod chrome;
pub mod drag_move;
pub mod hardware_probe;
pub mod maximize_guard;
pub mod portable_paths;
pub mod resize;
pub mod virtual_desktop;

pub use capabilities::{
    clamp_text_scale_factor, parse_env_bool, parse_env_text_scale, probe_raw_runtime_env,
    refresh_runtime_capabilities, resolve_runtime_capabilities, runtime_capabilities,
    BackdropTier, RawRuntimeEnv, RenderTier, RuntimeCapabilities, RuntimeChaosOverrides,
    MAX_TEXT_SCALE_FACTOR, MIN_TEXT_SCALE_FACTOR, WIN10_SIMULATED_BUILD,
    WIN11_BACKDROP_MIN_BUILD, WIN11_MIN_BUILD,
};

pub use chrome::{
    apply_dwm_popup_surface_backdrop, apply_dwm_popup_surface_backdrop_force,
    apply_dwm_surface_backdrop, apply_dwm_surface_backdrop_force, apply_universal_chrome,
    apply_window_rect_two_stage, backdrop_capability_report_from_runtime,
    center_window_with_dip_size, cleanup_dwm_backdrop_cache,
    compute_dwm_backdrop_diff, display_or_theme_change_epoch, force_foreground_window,
    force_hide_hwnd,
    has_active_translucent_backdrop, hit_test_8way_rect, install_gpui_ime_observer,
    install_gpui_maximize_backdrop_guard, install_universal_frameless_subclass,
    is_any_mouse_button_down, is_cursor_outside_hwnd, is_ime_composing, is_window_maximized,
    pack_wm_size_lparam, probe_backdrop_capabilities, query_desired_maximized_outer_rect,
    query_windows_build_number, reassert_dwm_surface_backdrop, record_external_dwm_backdrop_mode,
    resolve_effective_dwm_backdrop, resolve_ime_composing_from_composition_lparam,
    set_window_maximized, set_window_topmost, uninstall_universal_frameless_subclass,
    unpack_wm_size_lparam, update_window_normal_placement_silently, window_dpi_scale,
    BackdropCapabilityReport, DwmBackdropDiff, DwmBackdropMode, SwapchainResyncAction,
    SwapchainResyncTracker, UniversalWindowChromeConfig,
};
pub use drag_move::{
    compute_clamped_no_activate_drag_origin, evaluate_no_activate_drag_mouse_move_flags,
    reanchor_drag_state_for_dpi_resize, NoActivateDragMouseEval, NoActivateDragSession,
    NoActivateDragState, NoActivateDragStep, MK_LBUTTON_FLAG, MK_RBUTTON_FLAG,
    NO_ACTIVATE_DRAG_MIN_VISIBLE_X_PX, NO_ACTIVATE_DRAG_MIN_VISIBLE_Y_PX,
    NO_ACTIVATE_DRAG_TIMER_ID, NO_ACTIVATE_DRAG_TIMER_MS,
};
pub use hardware_probe::{
    classify_adapter_name, probe_windows_gpu_environment, GpuAdapterClass, GpuEnvironmentReport,
    RenderFallbackPolicy,
};
pub use maximize_guard::{
    clamp_maximized_nccalcsize_rect, clamp_maximized_windowpos_rect,
    compute_desired_maximized_outer_rect, compute_maximized_work_rect,
    compute_minmax_maximize_bounds, is_hwnd_flagged_full_monitor,
    is_immersive_color_set_setting_name, is_rect_covering_full_monitor,
    is_window_covering_full_monitor, query_desired_maximized_outer_rect_for_monitor,
    query_primary_monitor_work_origin, resize_frame_thickness_for_dpi,
    screen_rect_to_workspace_rect, should_heal_shrunken_maximized_window,
    workspace_rect_to_screen_rect, AutoHideTaskbarEdge, PhysicalRect, AUTOHIDE_TASKBAR_INSET_PX,
    FULLSCREEN_DWM_GUARD_INSET_PX, MAXIMIZED_HEAL_COVERAGE_PERCENT, MAXIMIZED_HEAL_TOLERANCE_PX,
    MAXIMIZED_OUTER_COVERAGE_PERCENT,
};
pub use portable_paths::{
    is_portable_mode, migrate_legacy_dir_if_portable, migrate_legacy_file_if_portable,
    resolve_tools3000_data_dir,
};
pub use resize::{
    ensure_resizable_frameless_style_bits, ensure_resizable_frameless_style_in_place,
    hit_test_8way_with_corner, hit_test_8way_with_top_edge, is_resize_hit_test,
    sc_size_wparam_for_hit_test, strip_frameless_caption_style_bits,
    strip_no_activate_style_in_place, DEFAULT_RESIZE_CORNER_DIP, DEFAULT_RESIZE_EDGE_DIP,
    DEFAULT_TOP_RESIZE_EDGE_WITH_DRAG_STRIP_DIP,
};
pub use virtual_desktop::{
    ensure_window_on_current_virtual_desktop, is_window_cloaked,
    is_window_on_current_virtual_desktop, query_current_virtual_desktop_guid,
    should_migrate_window_to_current_desktop,
};
#[cfg(test)]
pub use chrome::bump_display_or_theme_change_epoch_for_test;
