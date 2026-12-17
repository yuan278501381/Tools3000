pub mod chrome;
pub mod hardware_probe;

pub use chrome::{
    apply_dwm_popup_surface_backdrop, apply_dwm_popup_surface_backdrop_force,
    apply_dwm_surface_backdrop, apply_dwm_surface_backdrop_force, apply_universal_chrome,
    apply_window_rect_two_stage, center_window_with_dip_size, cleanup_dwm_backdrop_cache,
    compute_dwm_backdrop_diff, force_foreground_window, force_hide_hwnd, hit_test_8way_rect,
    install_universal_frameless_subclass, is_any_mouse_button_down, is_cursor_outside_hwnd,
    is_ime_composing, is_window_maximized, probe_backdrop_capabilities,
    query_windows_build_number, resolve_effective_dwm_backdrop, set_window_maximized,
    set_window_topmost, uninstall_universal_frameless_subclass, window_dpi_scale,
    BackdropCapabilityReport, DwmBackdropDiff, DwmBackdropMode, UniversalWindowChromeConfig,
};
pub use hardware_probe::{
    classify_adapter_name, probe_windows_gpu_environment, GpuAdapterClass, GpuEnvironmentReport,
    RenderFallbackPolicy,
};
