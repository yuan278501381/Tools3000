use super::ChoiceOption;

pub(super) const VIEWER_NAV_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "default", label_key: "", fallback_zh: "默认", fallback_en: "Default" },
    ChoiceOption { value: "left_right", label_key: "", fallback_zh: "← / →", fallback_en: "Left / Right" },
    ChoiceOption { value: "up_down", label_key: "", fallback_zh: "↑ / ↓", fallback_en: "Up / Down" },
    ChoiceOption { value: "page_keys", label_key: "", fallback_zh: "PageUp / PageDown", fallback_en: "PageUp / PageDown" },
    ChoiceOption { value: "a_d", label_key: "", fallback_zh: "A / D", fallback_en: "A / D" },
    ChoiceOption { value: "j_k", label_key: "", fallback_zh: "J / K", fallback_en: "J / K" },
];
pub(super) const VIEWER_ZOOM_CHOICES: &[ChoiceOption] = &[
    ChoiceOption { value: "default", label_key: "", fallback_zh: "默认", fallback_en: "Default" },
    ChoiceOption { value: "brackets", label_key: "", fallback_zh: "[ / ]", fallback_en: "[ / ]" },
    ChoiceOption { value: "f7_f8", label_key: "", fallback_zh: "F7 / F8", fallback_en: "F7 / F8" },
];
