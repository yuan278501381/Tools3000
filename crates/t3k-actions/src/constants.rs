//! `t3k-actions` 不可变业务常量单一事实源（SSOT）。

pub const ACTIONS_MODULE_ID: &str = "actions";

pub const CORE_CLOSE_OBSERVE_TIMEOUT_MS: u32 = 40;
pub const VOLUME_FEEDBACK_SOUND_MIN_INTERVAL_MS: u64 = 150;
pub const SYSTEM_VOLUME_FEEDBACK_DELAY_MS: u32 = 25;

pub const DEFAULT_GESTURE_SPATIAL_MIN_EDGE_DP: i32 = 44;
pub const DEFAULT_GESTURE_SPATIAL_SCREENSHOT_PADDING_DP: i32 = 6;
pub const DEFAULT_GESTURE_SPATIAL_OCR_PADDING_DP: i32 = 8;
pub const MIN_CLAMPED_SPATIAL_CAPTURE_EDGE_PX: i32 = 8;

pub const MAX_REGEX_PATTERN_BYTES: usize = 2_048;
pub const MAX_PIPELINE_STEPS: usize = 32;
pub const MAX_FILE_HASH_BYTES: u64 = 256 * 1024 * 1024;
pub const MAX_FILE_HASH_COUNT: usize = 32;
pub const TAG_INTERNAL_KB_EXTRA_INFO: usize = 0x5433_4B42; // "T3KB"

pub const EXTERNAL_SCRIPT_MIN_TIMEOUT_MS: u32 = 500;
pub const EXTERNAL_SCRIPT_DEFAULT_TIMEOUT_MS: u32 = 5_000;
pub const EXTERNAL_SCRIPT_MAX_TIMEOUT_MS: u32 = 30_000;
pub const EXTERNAL_SCRIPT_MAX_PIPE_BYTES: usize = 2 * 1024 * 1024;

pub const CFG_WORKFLOWS_ITEMS: &str = "/workflows/items";
pub const CFG_WORKFLOWS_PRESET_OVERRIDES: &str = "/workflows/presetOverrides";
pub const CFG_SUPER_PANEL_HIDDEN_BUILTINS: &str = "/superPanel/hiddenBuiltinIds";
pub const CFG_CLOSE_TAB_FALLBACK_POLICY: &str = "/gesture/closeTabFallbackPolicy";
pub const CFG_VOLUME_FEEDBACK_SOUND: &str = "/general/volumeFeedbackSound";

pub const TRANSLATE_IN_PLACE_PRESET_ID: &str = "preset.translate_replace";
pub const TRANSLATE_IN_PLACE_PRESET_ALIAS: &str = "preset.translate_inplace";
pub const TRANSLATE_IN_PLACE_HOTKEY_PATH: &str = "/hotkeys/Translate In-Place";
pub const TRANSLATE_IN_PLACE_DEFAULT_HOTKEY: &str = "Alt+Shift+X";

pub const ZH_CONVERT_PRESET_ID: &str = "preset.zh_convert_replace";
pub const ZH_CONVERT_HOTKEY_NAME: &str = "Convert Chinese Script";
pub const ZH_CONVERT_HOTKEY_ALIAS_NAME: &str = "QuickTranslateZhConvert";
pub const ZH_CONVERT_HOTKEY_PATH: &str = "/hotkeys/Convert Chinese Script";
pub const ZH_CONVERT_HOTKEY_ALIAS_PATH: &str = "/hotkeys/QuickTranslateZhConvert";

pub const BROWSER_WHEEL_PULSE_STEPS: u32 = 24;
pub const BROWSER_WHEEL_PULSE_DETENT: i16 = 120 * 12;

pub const RECOMMENDED_MOUSE_DRAG_TRIGGERS: &[&str] = &[
    "",
    "alt+left",
    "alt+right",
    "ctrl+left",
    "ctrl+right",
    "shift+left",
    "shift+right",
    "ctrl+alt+left",
    "ctrl+alt+right",
    "alt+shift+left",
    "ctrl+shift+left",
    "ctrl+alt+shift+left",
    "middle",
    "alt+middle",
    "x1",
    "x2",
];
