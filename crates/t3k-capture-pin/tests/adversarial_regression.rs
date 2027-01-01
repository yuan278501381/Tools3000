//! Gate 2 永久回归测试：`t3k-capture-pin` 可复现算法与边界缺陷。

#![cfg(feature = "full")]

use t3k_capture_pin::{
    PinFoldThumbnailMode, PinFoldThumbnailPolicy, PinSpawnCalculator, PinZoomPolicy,
};
use t3k_graphics::RectI;

#[test]
fn regression_fold_thumb_window_size_infinity_dpi_scale() {
    let (w_inf, h_inf) = PinFoldThumbnailPolicy::compute_thumb_window_size(
        f32::INFINITY,
        200,
        200,
        PinFoldThumbnailMode::Smart,
    );
    assert!(
        w_inf <= 1024 && h_inf <= 1024,
        "compute_thumb_window_size with INFINITY dpi_scale exploded to ({w_inf}, {h_inf})"
    );
}

#[test]
fn regression_zoom_policy_nan_scale_protection() {
    let zoom_nan = PinZoomPolicy::compute_wheel_zoom_target(f64::NAN, 120, false, 100, 100);
    assert!(
        zoom_nan.target_scale.is_finite(),
        "NaN current_scale produced NaN target_scale: {:?}",
        zoom_nan
    );
}

#[test]
fn regression_spawn_calculator_nan_dpi_scale_cascade() {
    let left_top_mon = RectI::new(-2560, -1440, 0, 0);
    let p0 = PinSpawnCalculator::compute_cascaded_origin(
        200,
        150,
        left_top_mon,
        None,
        0,
        f32::NAN,
    );
    let p1 = PinSpawnCalculator::compute_cascaded_origin(
        200,
        150,
        left_top_mon,
        None,
        1,
        f32::NAN,
    );
    assert_ne!(
        p0, p1,
        "NaN dpi_scale collapsed 6-step cascade origin to identical point {p0:?}"
    );
}
