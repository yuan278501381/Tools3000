pub(super) fn custom_image_navigation(keys: &str, key: &str) -> Option<i32> {
    let pair = match keys {
        "left_right" => ("left", "right"),
        "up_down" => ("up", "down"),
        "page_keys" => ("pageup", "pagedown"),
        "a_d" => ("a", "d"),
        "j_k" => ("j", "k"),
        _ => return None,
    };
    if key.eq_ignore_ascii_case(pair.0) { Some(-1) } else if key.eq_ignore_ascii_case(pair.1) { Some(1) } else { None }
}

pub(super) fn image_wheel_should_navigate(opt_in: bool, ctrl_down: bool) -> bool {
    opt_in && !ctrl_down
}

pub(super) fn custom_image_zoom(keys: &str, key: &str) -> Option<f32> {
    let pair = match keys {
        "brackets" => ("[", "]"),
        "f7_f8" => ("f7", "f8"),
        _ => return None,
    };
    if key == pair.0 { Some(-0.25) } else if key == pair.1 { Some(0.25) } else { None }
}

#[cfg(test)]
mod image_key_preference_tests {
    #[test]
    fn optional_pairs_preserve_default_and_do_not_overlap() {
        assert!(!super::image_wheel_should_navigate(false, false));
        assert!(!super::image_wheel_should_navigate(false, true));
        assert!(super::image_wheel_should_navigate(true, false));
        assert!(!super::image_wheel_should_navigate(true, true));
        assert_eq!(super::custom_image_navigation("up_down", "up"), Some(-1));
        assert_eq!(super::custom_image_navigation("a_d", "D"), Some(1));
        assert_eq!(super::custom_image_navigation("default", "up"), None);
        assert_eq!(super::custom_image_zoom("brackets", "["), Some(-0.25));
        assert_eq!(super::custom_image_zoom("f7_f8", "f8"), Some(0.25));
        assert_eq!(super::custom_image_zoom("default", "f8"), None);
    }
}
