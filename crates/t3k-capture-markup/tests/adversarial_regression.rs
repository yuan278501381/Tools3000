//! Gate 2 永久回归测试：`t3k-capture-markup` 可复现算法与边界缺陷。

#![cfg(feature = "windows-pal")]

use t3k_capture_markup::{
    InPlaceTranslateLayoutConstraints, MarkupColor, MarkupElement, MarkupTool, PointI,
    TextReplaceBgMode, TextReplaceEngine, TextReplaceFontClass, TextReplaceRenderSpec,
    apply_blur_effect, apply_inpaint_element_to_canvas,
    looks_like_sql_statement_or_clause, should_skip_translation, solve_in_place_translate_layout,
};
use t3k_graphics::{ImageBuf, PixelFormat, RectI};

fn make_checkerboard_64() -> ImageBuf {
    let mut img =
        ImageBuf::filled_bgra(64, 64, PixelFormat::Bgra8Straight, [50, 100, 150, 255]).unwrap();
    for y in 0..64 {
        let row = img.row_mut(y);
        for x in 0..64usize {
            let v = if ((x as u32 + y) & 1) == 0 { 20u8 } else { 230u8 };
            let o = x * 4;
            row[o] = v;
            row[o + 1] = 255 - v;
            row[o + 2] = v;
            row[o + 3] = 255;
        }
    }
    img
}

#[test]
fn regression_out_of_bounds_blur_must_not_corrupt_canvas() {
    let textured = make_checkerboard_64();
    let mut blur_oob = MarkupElement::new(2, MarkupTool::Blur);
    blur_oob.start_pt = PointI::new(-10, -10);
    blur_oob.end_pt = PointI::new(-2, -2);
    blur_oob.blur_radius = 20.0;
    let mut canvas = textured.clone();
    apply_blur_effect(&mut canvas, &blur_oob);
    assert_eq!(
        canvas.as_bytes(),
        textured.as_bytes(),
        "out-of-bounds Blur at (-10,-10)..(-2,-2) must not mutate canvas pixel (0,0)"
    );
}

#[test]
fn regression_out_of_bounds_inpaint_must_not_corrupt_canvas() {
    let textured = make_checkerboard_64();
    let mut inpaint_oob = MarkupElement::new(3, MarkupTool::Inpaint);
    inpaint_oob.start_pt = PointI::new(-100, -100);
    inpaint_oob.end_pt = PointI::new(-20, -20);
    let mut canvas = textured.clone();
    let _ = apply_inpaint_element_to_canvas(&mut canvas, &inpaint_oob, false);
    assert_eq!(
        canvas.as_bytes(),
        textured.as_bytes(),
        "out-of-bounds Inpaint at (-100,-100)..(-20,-20) must not mutate canvas pixel (0,0)"
    );
}

#[test]
fn regression_out_of_bounds_text_replace_must_not_corrupt_canvas() {
    let textured = make_checkerboard_64();
    let mut canvas = textured.clone();
    let spec = TextReplaceRenderSpec {
        source_rect: RectI::new(-120, -80, -40, -50),
        char_boxes: Vec::new(),
        original_text: "Old".to_string(),
        new_text: "New".to_string(),
        text_color: MarkupColor::RED,
        font_size_px: 16.0,
        font_weight: 700,
        font_class: TextReplaceFontClass::UiSans,
        offset_x: 0.0,
        offset_y: 0.0,
        bg_mode: TextReplaceBgMode::CleanPlane,
        style_initialized: true,
        reflow_right_tail: false,
        right_tail_rect: RectI::default(),
    };
    let _ = TextReplaceEngine::render_replacement(&mut canvas, &spec);
    assert_eq!(
        canvas.as_bytes(),
        textured.as_bytes(),
        "out-of-bounds TextReplace must not mutate canvas pixel (0,0)"
    );
}

#[test]
fn regression_magnifier_lens_center_allows_origin_zero_zero() {
    let mut mag = MarkupElement::new(1, MarkupTool::Magnifier);
    mag.start_pt = PointI::new(100, 100);
    mag.end_pt = PointI::new(0, 0);
    mag.magnifier_callout_mode = true;
    assert_eq!(
        mag.magnifier_lens_center(),
        PointI::new(0, 0),
        "magnifier lens dragged to (0,0) must not snap back to start_pt"
    );
}

#[test]
fn regression_in_place_translate_sql_firewall_without_semicolon() {
    assert!(
        looks_like_sql_statement_or_clause("SELECT id, name FROM users"),
        "SQL SELECT without semicolon/dot must be blocked by translation firewall"
    );
    assert!(
        looks_like_sql_statement_or_clause("SELECT name FROM users WHERE age > 18"),
        "SQL WHERE with '>' comparison must be blocked"
    );
    assert!(
        looks_like_sql_statement_or_clause("WITH cte AS (SELECT id FROM users) SELECT id FROM cte"),
        "SQL CTE WITH statement must be blocked"
    );
    assert!(!should_skip_translation("Select an item from the list."));
}

#[test]
fn regression_in_place_translate_single_quoted_json_and_unc_paths() {
    assert!(
        should_skip_translation("'apiKey': 'abc123'"),
        "single-quoted JSON key-value line must be skipped"
    );
    assert!(
        should_skip_translation(r"\\fileserver\share\build\artifact.zip"),
        "UNC path must be skipped"
    );
}

#[test]
fn regression_in_place_translate_layout_zero_width_target_box() {
    let layout = solve_in_place_translate_layout(
        "测试文本",
        &InPlaceTranslateLayoutConstraints {
            target_box: RectI::new(10, 10, 10, 40),
            ..Default::default()
        },
    );
    assert!(
        layout.effective_box.is_valid(),
        "solve_in_place_translate_layout must return a valid RectI when target_box width is 0, got {:?}",
        layout.effective_box
    );
}
