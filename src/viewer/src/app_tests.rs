#[test]
    fn mouse_wheel_navigation_mode_preserves_default_and_respects_ctrl() {
        for ctrl in [false, true] {
            assert!(!super::wheel_should_navigate(false, ctrl, false));
            assert!(super::wheel_should_navigate(false, ctrl, true));
        }
        for filmstrip in [false, true] {
            assert!(super::wheel_should_navigate(true, false, filmstrip));
            assert!(!super::wheel_should_navigate(true, true, filmstrip));
        }
    }

#[test]
fn optional_keyboard_pairs_are_independent_and_default_is_inert() {
    assert_eq!(super::custom_viewer_navigation("up_down", super::VK_UP.0), Some(-1));
    assert_eq!(super::custom_viewer_navigation("page_keys", super::VK_NEXT.0), Some(1));
    assert_eq!(super::custom_viewer_navigation("default", super::VK_UP.0), None);
    assert_eq!(super::custom_viewer_zoom("brackets", 0xDB), Some(false));
    assert_eq!(super::custom_viewer_zoom("f7_f8", 0x77), Some(true));
    assert_eq!(super::custom_viewer_zoom("default", 0x77), None);
}

use super::{
    compute_next_filmstrip_offset, compute_window_center_compensation_dip,
    compute_windowed_outer_rect, compute_zoom_badge_alpha, format_window_title,
    next_index_after_delete, should_auto_window_on_deactivate,
    should_restore_overlay_on_double_click, should_restore_overlay_on_titlebar_maximize,
    should_skip_navigation,
};
use crate::constants::{
    WINDOWED_MAX_WORKAREA_RATIO, WINDOWED_MIN_CLIENT_H_DIP, WINDOWED_MIN_CLIENT_W_DIP,
    ZOOM_BADGE_FADE_MS, ZOOM_BADGE_HOLD_MS,
};
use crate::types::{LifecyclePhase, RectF, ToolbarAction, WindowMode};
use crate::ui_layout::HitTarget;
use std::path::Path;
use std::time::{Duration, Instant};
use windows::Win32::Foundation::RECT;

#[test]
fn zoom_badge_holds_then_fades_cleanly() {
    let t0 = Instant::now();
    assert!((compute_zoom_badge_alpha(None, t0) - 0.0).abs() < 1e-6);
    assert!((compute_zoom_badge_alpha(Some(t0), t0 + Duration::from_millis(200)) - 1.0).abs() < 1e-6);
    let mid = compute_zoom_badge_alpha(
        Some(t0),
        t0 + Duration::from_millis(ZOOM_BADGE_HOLD_MS + ZOOM_BADGE_FADE_MS / 2),
    );
    assert!(mid > 0.05 && mid < 0.95, "淡出中段应在 (0,1) 之间，实际 {mid}");
    let done = compute_zoom_badge_alpha(
        Some(t0),
        t0 + Duration::from_millis(ZOOM_BADGE_HOLD_MS + ZOOM_BADGE_FADE_MS + 10),
    );
    assert!((done - 0.0).abs() < 1e-6);
}

#[test]
fn rapid_hold_left_or_right_never_flings_filmstrip_off_center() {
    for len in [2usize, 4, 12] {
        for step in [-1isize, 1] {
            let mut cur = 0usize;
            let mut offset = 0.0f32;
            for _ in 0..40 {
                offset *= 0.65;
                let next = (cur as isize + step).rem_euclid(len as isize) as usize;
                offset = compute_next_filmstrip_offset(cur, offset, next, len);
                cur = next;
                let anchor = cur as f32 + offset;
                assert!(
                    offset.abs() <= 1.5001,
                    "len={len} step={step}: offset 漂移越界: {offset}"
                );
                assert!(
                    anchor >= -0.0001 && anchor <= (len - 1) as f32 + 0.0001,
                    "len={len} step={step}: 视觉锚点越出缩略图范围: anchor={anchor}"
                );
            }
        }
    }
}

#[test]
fn delete_non_last_image_never_freezes_navigation() {
    let mut siblings = vec![
        Path::new("a.png").to_path_buf(),
        Path::new("b.png").to_path_buf(),
        Path::new("c.png").to_path_buf(),
    ];
    siblings.remove(0);
    let next = next_index_after_delete(siblings.len(), 0).expect("仍有剩余图片");
    assert_eq!(next, 0);
    assert!(!should_skip_navigation(0, next, None, Some(siblings[next].as_path())));
    assert!(!should_skip_navigation(
        0,
        next,
        Some(Path::new("a.png")),
        Some(siblings[next].as_path())
    ));
    assert!(should_skip_navigation(
        0,
        0,
        Some(Path::new("b.png")),
        Some(siblings[0].as_path())
    ));

    siblings.remove(1);
    assert_eq!(next_index_after_delete(siblings.len(), 1), Some(0));

    siblings.remove(0);
    assert_eq!(next_index_after_delete(siblings.len(), 0), None);
}

#[test]
fn window_center_compensation_handles_all_four_taskbar_edges() {
    let full = RECT { left: 0, top: 0, right: 1920, bottom: 1080 };
    let work_bottom = RECT { left: 0, top: 0, right: 1920, bottom: 1032 };
    let (dx, dy) = compute_window_center_compensation_dip(work_bottom, full, 96.0);
    assert!((dx - 0.0).abs() < 1e-3 && (dy - (-24.0)).abs() < 1e-3);

    let work_top = RECT { left: 0, top: 48, right: 1920, bottom: 1080 };
    let (dx, dy) = compute_window_center_compensation_dip(work_top, full, 96.0);
    assert!((dx - 0.0).abs() < 1e-3 && (dy - 24.0).abs() < 1e-3);

    let work_left = RECT { left: 80, top: 0, right: 1920, bottom: 1080 };
    let (dx, dy) = compute_window_center_compensation_dip(work_left, full, 144.0);
    assert!((dx - (40.0 / 1.5)).abs() < 1e-2 && (dy - 0.0).abs() < 1e-3);

    let work_right = RECT { left: 0, top: 0, right: 1840, bottom: 1080 };
    let (dx, dy) = compute_window_center_compensation_dip(work_right, full, 96.0);
    assert!((dx - (-40.0)).abs() < 1e-3 && (dy - 0.0).abs() < 1e-3);
}

#[test]
fn windowed_outer_rect_respects_min_max_aspect_and_workarea_clamp() {
    let work = RECT { left: 0, top: 0, right: 1920, bottom: 1032 };
    let insets = (8, 31, 8, 8);

    let small_rc = RectF::new(860.0, 416.0, 1060.0, 616.0);
    let out_small = compute_windowed_outer_rect(small_rc, (0, 0), work, 96.0, insets);
    let client_w_small = (out_small.right - out_small.left) - (insets.0 + insets.2);
    let client_h_small = (out_small.bottom - out_small.top) - (insets.1 + insets.3);
    assert!(client_w_small >= WINDOWED_MIN_CLIENT_W_DIP as i32);
    assert!(client_h_small >= WINDOWED_MIN_CLIENT_H_DIP as i32);

    let huge_rc = RectF::new(-500.0, -300.0, 2600.0, 1400.0);
    let out_huge = compute_windowed_outer_rect(huge_rc, (0, 0), work, 96.0, insets);
    let max_w = (1920.0 * WINDOWED_MAX_WORKAREA_RATIO).ceil() as i32 + 2;
    let max_h = (1032.0 * WINDOWED_MAX_WORKAREA_RATIO).ceil() as i32 + 2;
    assert!(out_huge.right - out_huge.left <= max_w);
    assert!(out_huge.bottom - out_huge.top <= max_h);
    assert!(out_huge.left >= work.left && out_huge.right <= work.right);
    assert!(out_huge.top >= work.top && out_huge.bottom <= work.bottom);

    let dragged_right = RectF::new(1500.0, 200.0, 2200.0, 900.0);
    let out_drag = compute_windowed_outer_rect(dragged_right, (0, 0), work, 96.0, insets);
    assert!(out_drag.right <= work.right);
    assert!(out_drag.left >= work.left);
    assert!(out_drag.top >= work.top && out_drag.bottom <= work.bottom);
}

#[test]
fn auto_window_on_deactivate_state_machine_respects_all_guards() {
    assert!(should_auto_window_on_deactivate(
        WindowMode::Overlay,
        LifecyclePhase::Viewing,
        false,
        true,
        false,
    ));
    assert!(should_auto_window_on_deactivate(
        WindowMode::Overlay,
        LifecyclePhase::Opening,
        false,
        true,
        false,
    ));
    assert!(!should_auto_window_on_deactivate(
        WindowMode::Overlay,
        LifecyclePhase::Viewing,
        true,
        true,
        false,
    ));
    assert!(!should_auto_window_on_deactivate(
        WindowMode::Overlay,
        LifecyclePhase::Slideshow,
        false,
        true,
        false,
    ));
    assert!(!should_auto_window_on_deactivate(
        WindowMode::Overlay,
        LifecyclePhase::Closing,
        false,
        true,
        false,
    ));
    assert!(!should_auto_window_on_deactivate(
        WindowMode::Windowed,
        LifecyclePhase::Viewing,
        false,
        true,
        false,
    ));
    assert!(!should_auto_window_on_deactivate(
        WindowMode::Overlay,
        LifecyclePhase::Viewing,
        false,
        false,
        false,
    ));
    assert!(!should_auto_window_on_deactivate(
        WindowMode::Overlay,
        LifecyclePhase::Viewing,
        false,
        true,
        true,
    ));
}

#[test]
fn windowed_double_click_restores_overlay_only_on_canvas_or_backdrop() {
    assert!(should_restore_overlay_on_double_click(
        WindowMode::Windowed,
        HitTarget::ImageCanvas,
        false,
    ));
    assert!(should_restore_overlay_on_double_click(
        WindowMode::Windowed,
        HitTarget::EmptyBackdrop,
        false,
    ));
    assert!(!should_restore_overlay_on_double_click(
        WindowMode::Windowed,
        HitTarget::ToolbarButton(ToolbarAction::NextImage),
        false,
    ));
    assert!(!should_restore_overlay_on_double_click(
        WindowMode::Windowed,
        HitTarget::FilmstripItem(0),
        false,
    ));
    assert!(!should_restore_overlay_on_double_click(
        WindowMode::Overlay,
        HitTarget::ImageCanvas,
        false,
    ));
    assert!(!should_restore_overlay_on_double_click(
        WindowMode::Windowed,
        HitTarget::ImageCanvas,
        true,
    ));
}

#[test]
fn windowed_titlebar_dblclk_and_maximize_restore_overlay() {
    assert!(should_restore_overlay_on_titlebar_maximize(
        WindowMode::Windowed,
        false,
        false,
    ));
    assert!(!should_restore_overlay_on_titlebar_maximize(
        WindowMode::Overlay,
        false,
        false,
    ));
    assert!(!should_restore_overlay_on_titlebar_maximize(
        WindowMode::Windowed,
        true,
        false,
    ));
    assert!(!should_restore_overlay_on_titlebar_maximize(
        WindowMode::Windowed,
        false,
        true,
    ));
}

#[test]
fn window_title_formats_filename_cleanly() {
    assert_eq!(
        format_window_title(Some(Path::new(r"C:\Photos\image3.png"))),
        "image3.png - Tools3000 Picasa Viewer"
    );
    assert_eq!(format_window_title(None), "Tools3000 Picasa Viewer");
}

#[test]
fn async_sibling_scan_merge_preserves_current_image_and_order() {
    let cur = Path::new(r"C:\Photos\img_2.png");
    let scanned = vec![
        Path::new(r"C:\Photos\img_1.png").to_path_buf(),
        Path::new(r"C:\Photos\IMG_2.PNG").to_path_buf(),
        Path::new(r"C:\Photos\img_10.png").to_path_buf(),
    ];
    let (merged, idx) = super::merge_scanned_siblings(Some(cur), scanned, 0)
        .expect("应成功合并目录扫描结果");
    assert_eq!(merged.len(), 3);
    assert_eq!(idx, 1);

    let missing = vec![Path::new(r"C:\Photos\other.png").to_path_buf()];
    let (merged2, idx2) = super::merge_scanned_siblings(Some(cur), missing, 0)
        .expect("缺失当前图时应保底插入");
    assert_eq!(idx2, 0);
    assert_eq!(merged2[0], cur);
}

#[test]
fn windowed_drag_moves_window_only_when_image_does_not_overflow_viewport() {
    assert!(super::should_drag_window_in_windowed_mode(
        WindowMode::Windowed,
        0.0,
        0.0
    ));
    assert!(!super::should_drag_window_in_windowed_mode(
        WindowMode::Windowed,
        120.0,
        0.0
    ));
    assert!(!super::should_drag_window_in_windowed_mode(
        WindowMode::Windowed,
        0.0,
        40.0
    ));
    assert!(!super::should_drag_window_in_windowed_mode(
        WindowMode::Overlay,
        0.0,
        0.0
    ));
}

#[test]
fn overlay_drag_detach_rect_tracks_cursor_titlebar_and_clamps_to_workarea() {
    let base = RECT { left: 100, top: 100, right: 900, bottom: 700 };
    let work = RECT { left: 0, top: 0, right: 1920, bottom: 1032 };
    let detached = super::compute_detached_drag_outer_rect(
        base,
        windows::Win32::Foundation::POINT { x: 960, y: 20 },
        work,
        32,
    );
    assert_eq!(detached.right - detached.left, 800);
    assert_eq!(detached.bottom - detached.top, 600);
    assert!(((detached.left + detached.right) / 2 - 960).abs() <= 1);
    assert!(detached.top >= work.top && detached.bottom <= work.bottom);
    assert!(detached.left >= work.left && detached.right <= work.right);
}

#[test]
fn ocr_shortcuts_do_not_conflict_with_open_file_or_pin() {
    assert_eq!(
        super::resolve_ocr_or_open_shortcut(b'O' as u16, true, true),
        Some(ToolbarAction::OcrImage)
    );
    assert_eq!(
        super::resolve_ocr_or_open_shortcut(b'T' as u16, false, false),
        Some(ToolbarAction::OcrImage)
    );
    assert_eq!(super::resolve_ocr_or_open_shortcut(b'T' as u16, true, false), None);
    assert_eq!(super::resolve_ocr_or_open_shortcut(b'T' as u16, false, true), None);
    assert_eq!(
        super::resolve_ocr_or_open_shortcut(b'O' as u16, false, false),
        Some(ToolbarAction::OpenImageFile)
    );
    assert_eq!(
        super::resolve_ocr_or_open_shortcut(b'O' as u16, true, false),
        Some(ToolbarAction::OpenImageFile)
    );
    assert_eq!(super::resolve_ocr_or_open_shortcut(b'P' as u16, false, false), None);
}
