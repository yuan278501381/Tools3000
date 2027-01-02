//! `t3k-hooks` 全域不可变常量单一事实源 (SSOT)。
//!
//! 严格遵守零硬编码、零魔术字面量、避开 Windows 宏冲突命名规则。

/// Win32 `RegisterHotKey` 修饰键位标志常量（加 `WIN_MOD_` 前缀避免与 Windows 宏冲突）。
pub const WIN_MOD_NONE: u32 = 0x0000;
pub const WIN_MOD_ALT: u32 = 0x0001;
pub const WIN_MOD_CONTROL: u32 = 0x0002;
pub const WIN_MOD_SHIFT: u32 = 0x0004;
pub const WIN_MOD_WIN: u32 = 0x0008;
pub const WIN_MOD_NOREPEAT: u32 = 0x4000;

/// 物理修饰键 8 位位图常量单一事实源（`HotkeyDef::mod_side_mask` 与 `KeyboardHookEngine` 共享）。
pub const MOD_SIDE_BIT_LCTRL: u8 = 0x01;
pub const MOD_SIDE_BIT_RCTRL: u8 = 0x02;
pub const MOD_SIDE_BIT_LALT: u8 = 0x04;
pub const MOD_SIDE_BIT_RALT: u8 = 0x08;
pub const MOD_SIDE_BIT_LSHIFT: u8 = 0x10;
pub const MOD_SIDE_BIT_RSHIFT: u8 = 0x20;
pub const MOD_SIDE_BIT_LWIN: u8 = 0x40;
pub const MOD_SIDE_BIT_RWIN: u8 = 0x80;

/// 4 位统一修饰键掩码常量（用于物理态与软释放修饰键协同）。
pub const APP_MOD_MASK_CTRL: u8 = 0x01;
pub const APP_MOD_MASK_ALT: u8 = 0x02;
pub const APP_MOD_MASK_SHIFT: u8 = 0x04;
pub const APP_MOD_MASK_WIN: u8 = 0x08;
pub const APP_MOD_MASK_ALL: u8 =
    APP_MOD_MASK_CTRL | APP_MOD_MASK_ALT | APP_MOD_MASK_SHIFT | APP_MOD_MASK_WIN;

/// 常用 Win32 虚拟键码常量（无 `<windows.h>` 依赖，便于纯逻辑层与离线单测跨平台使用）。
pub const VK_LBUTTON: u32 = 0x01;
pub const VK_RBUTTON: u32 = 0x02;
pub const VK_MBUTTON: u32 = 0x04;
pub const VK_XBUTTON2: u32 = 0x06;
pub const VK_BACK: u32 = 0x08;
pub const VK_TAB: u32 = 0x09;
pub const VK_RETURN: u32 = 0x0D;
pub const VK_SHIFT: u32 = 0x10;
pub const VK_CONTROL: u32 = 0x11;
pub const VK_MENU: u32 = 0x12;
pub const VK_PAUSE: u32 = 0x13;
pub const VK_CAPITAL: u32 = 0x14;
pub const VK_ESCAPE: u32 = 0x1B;
pub const VK_SPACE: u32 = 0x20;
pub const VK_PRIOR: u32 = 0x21;
pub const VK_NEXT: u32 = 0x22;
pub const VK_END: u32 = 0x23;
pub const VK_HOME: u32 = 0x24;
pub const VK_LEFT: u32 = 0x25;
pub const VK_UP: u32 = 0x26;
pub const VK_RIGHT: u32 = 0x27;
pub const VK_DOWN: u32 = 0x28;
pub const VK_SNAPSHOT: u32 = 0x2C;
pub const VK_INSERT: u32 = 0x2D;
pub const VK_DELETE: u32 = 0x2E;
pub const VK_LWIN: u32 = 0x5B;
pub const VK_RWIN: u32 = 0x5C;
pub const VK_APPS: u32 = 0x5D;
pub const VK_NUMPAD0: u32 = 0x60;
pub const VK_NUMPAD9: u32 = 0x69;
pub const VK_MULTIPLY: u32 = 0x6A;
pub const VK_ADD: u32 = 0x6B;
pub const VK_SUBTRACT: u32 = 0x6D;
pub const VK_DECIMAL: u32 = 0x6E;
pub const VK_DIVIDE: u32 = 0x6F;
pub const VK_F1: u32 = 0x70;
pub const VK_F2: u32 = 0x71;
pub const VK_F3: u32 = 0x72;
pub const VK_F4: u32 = 0x73;
pub const VK_F5: u32 = 0x74;
pub const VK_F9: u32 = 0x78;
pub const VK_F10: u32 = 0x79;
pub const VK_F12: u32 = 0x7B;
pub const VK_F24: u32 = 0x87;
pub const VK_NUMLOCK: u32 = 0x90;
pub const VK_SCROLL: u32 = 0x91;
pub const VK_LSHIFT: u32 = 0xA0;
pub const VK_RSHIFT: u32 = 0xA1;
pub const VK_LCONTROL: u32 = 0xA2;
pub const VK_RCONTROL: u32 = 0xA3;
pub const VK_LMENU: u32 = 0xA4;
pub const VK_RMENU: u32 = 0xA5;
pub const VK_VOLUME_MUTE: u32 = 0xAD;
pub const VK_VOLUME_DOWN: u32 = 0xAE;
pub const VK_VOLUME_UP: u32 = 0xAF;
pub const VK_MEDIA_NEXT_TRACK: u32 = 0xB0;
pub const VK_MEDIA_PREV_TRACK: u32 = 0xB1;
pub const VK_MEDIA_STOP: u32 = 0xB2;
pub const VK_MEDIA_PLAY_PAUSE: u32 = 0xB3;
pub const VK_OEM_1: u32 = 0xBA;
pub const VK_OEM_PLUS: u32 = 0xBB;
pub const VK_OEM_COMMA: u32 = 0xBC;
pub const VK_OEM_MINUS: u32 = 0xBD;
pub const VK_OEM_PERIOD: u32 = 0xBE;
pub const VK_OEM_2: u32 = 0xBF;
pub const VK_OEM_3: u32 = 0xC0;
pub const VK_OEM_4: u32 = 0xDB;
pub const VK_OEM_5: u32 = 0xDC;
pub const VK_OEM_6: u32 = 0xDD;
pub const VK_OEM_7: u32 = 0xDE;
pub const VK_OEM_8: u32 = 0xDF;
pub const VK_OEM_102: u32 = 0xE2;
/// Win32 合成掩码与保留虚键。
pub const VK_PACKET: u32 = 0xE7;
pub const VK_START_MENU_MASK: u32 = 0xE8;
pub const VK_NONAME: u32 = 0xFC;

/// 判定虚拟键码是否为需要携带 `KEYEVENTF_EXTENDEDKEY` 的 Win32 扩展键（单一事实源）。
///
/// 除方向键 / 导航键 / 右修饰键外，还覆盖音量键（`VK_VOLUME_MUTE/DOWN/UP`）与
/// 媒体控制键（`VK_MEDIA_NEXT_TRACK/PREV_TRACK/STOP/PLAY_PAUSE`）：它们的扫描码与
/// 普通字母键共用（如 `VK_VOLUME_UP` 扫描码 `0x30` 与 `B` 相同），`SendInput` 注入时
/// 缺少 `KEYEVENTF_EXTENDEDKEY` 会被前台应用（如浏览器网页）误判为字母键快捷键。
#[inline]
pub const fn is_extended_vk(vk: u32) -> bool {
    matches!(
        vk,
        0x21..=0x28 // PgUp/PgDn/End/Home/Left/Up/Right/Down
            | 0x2C  // PrintScreen
            | 0x2D  // Insert
            | 0x2E  // Delete
            | 0x5B  // LWin
            | 0x5C  // RWin
            | 0x5D  // Apps
            | 0x6F  // Divide
            | 0x90  // NumLock
            | 0xA3  // RControl
            | 0xA5  // RMenu
            | 0xAD  // Volume Mute
            | 0xAE  // Volume Down
            | 0xAF  // Volume Up
            | 0xB0  // Media Next Track
            | 0xB1  // Media Prev Track
            | 0xB2  // Media Stop
            | 0xB3  // Media Play/Pause
    )
}

/// 强制底层钩子接管热键配置路径单一事实源。
pub const FORCE_HOOK_HOTKEYS_CONFIG_KEY: &str = "/hotkeys/forceHookHotkeys";
/// 用户显式全屏豁免热键配置路径。
pub const USER_FULLSCREEN_EXEMPT_CONFIG_KEY: &str = "/hotkeys/fullscreenExempt";

/// 挂起恢复遭遇瞬时 OS 占用 (`ERROR_HOTKEY_ALREADY_REGISTERED`) 时的 3 轮有界退避阶梯（毫秒）。
pub const HOTKEY_RECONCILE_BACKOFF_MS: [u32; 3] = [300, 1200, 3000];

/// 搜索窗口内默认上下文预览快捷键与历史旧默认。
pub const DEFAULT_SEARCH_PREVIEW_SHORTCUT: &str = "Alt+P";
pub const LEGACY_DEFAULT_SEARCH_PREVIEW_SHORTCUT: &str = "Alt+Space";

/// 内部纯合成键盘事件的统一魔术签名 SSOT（入口无条件硬短路，绝不自环）。
pub const TAG_INTERNAL_KB: usize = 0x5433_4B42; // "T3KB"
pub const TAG_INTERNAL_REMAPPER: usize = 0x5433_4B52; // "T3KR"
pub const TAG_INTERNAL_PASTE_QUEUE: usize = 0x5433_5051; // "T3PQ"
pub const TAG_INTERNAL_TEXT_EXPANDER: usize = 0x5433_4B54; // "T3KT"
pub const TAG_INTERNAL_WINDOWKIT_FG: usize = 0x5433_4647; // "T3FG"

/// 键鼠映射逻辑按键产出的统一魔术签名 SSOT（"T3RO"：不短路、不重入 Remapper，完整参与修饰键与热键层）。
pub const TAG_REMAPPER_OUTPUT: usize = 0x5433_524F; // "T3RO"

/// 内部鼠标合成事件魔术签名（任何策略下无条件防自环排除）。
pub const TAG_INTERNAL_MOUSE: usize = 0x5433_4B52; // "T3KR"
pub const TAG_SCROLL_CAPTURE_WHEEL: usize = 0x5433_5343; // "T3SC"

/// 底层键盘钩子自愈与健康监测时间窗常量（毫秒）。
pub const SOFT_RELEASE_WINDOW_MS: u64 = 1500;
pub const PHYSICAL_MOD_STALE_HEAL_MS: u64 = 150;
pub const STALE_INJECTED_HOOK_VK_HEAL_MS: u64 = 1500;
pub const CONSUMED_CONTEXT_VK_TTL_MS: u64 = 1500;
pub const CONSUMED_TEXT_EXPANDER_VK_TTL_MS: u64 = 1500;
pub const NATIVE_CAPTURE_CONSUMED_KEYUP_TTL_MS: u64 = 2000;
pub const DEFAULT_EXTERNAL_STALE_THRESHOLD_MS: u64 = 3000;
pub const AUTO_REINSTALL_COOLDOWN_MS: u64 = 5000;
pub const FOCUS_RESTORE_HEALTH_PROBE_TIMEOUT_MS: u32 = 80;
pub const WM_KEYBOARD_HOOK_HEALTH_PROBE: u32 = 0x8000 + 0x37;
pub const HOOK_SLOW_CALLBACK_WARN_MS: u64 = 50;
pub const HOOK_DOWNSTREAM_SLOW_DEBUG_MS: u64 = 200;
pub const TAG_TEST_SYNTHETIC_CAPTURE: usize = 0x5433_5443; // "T3TC"

/// 双进程 64 字节无锁共享输入协调区二进制协议常量（与 `Tools3000_WindowKit.exe` 100% 对齐）。
pub const COHERENCE_MAGIC: u32 = 0x5433_4943; // "T3IC"
pub const COHERENCE_VERSION: u32 = 1;
pub const COHERENCE_FLAG_QUICK_SWITCH_ACTIVE: u32 = 1 << 0;
pub const COHERENCE_FLAG_QUICK_SWITCH_SEARCH_LOCKED: u32 = 1 << 1;
pub const COHERENCE_FLAG_HOST_CAPTURE_ACTIVE: u32 = 1 << 0;

/// SPSC 环形缓冲默认槽位数（2 的幂，容纳 1000Hz–8000Hz 高回报率突发）。
pub const SPSC_DEFAULT_CAPACITY: usize = 2048;

/// 鼠标流默认节流间隔（120Hz = ~8ms = 8000us）。
pub const MOUSE_STREAM_DEFAULT_THROTTLE_MS: u32 = 8;
pub const MOUSE_STREAM_DEFAULT_THROTTLE_US: i64 = 8_000;

/// 鼠标流点标志位。
pub const MOUSE_STREAM_FLAG_MOVE: u8 = 0x00;
pub const MOUSE_STREAM_FLAG_LCLICK: u8 = 0x01;
pub const MOUSE_STREAM_FLAG_RCLICK: u8 = 0x02;
pub const MOUSE_STREAM_FLAG_MCLICK: u8 = 0x04;

/// 冲突推荐引擎默认返回最大替代键数量。
pub const DEFAULT_MAX_CONFLICT_SUGGESTIONS: usize = 3;

/// R3.1 独立功能开关归属分类（用于热切换即时注销/重挂对应热键）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum HotkeyFeatureGroup {
    Screenshot,
    Recording,
    Pin,
    Ocr,
    CoreEfficiency,
    GestureAndKeycast,
}

/// 具名全局热键规格定义（用于 33 全局热键 SSOT 目录）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct NamedHotkeySpec {
    pub name: &'static str,
    pub default_shortcut: &'static str,
    pub feature_group: HotkeyFeatureGroup,
    pub prefer_hook: bool,
}

/// 对标 `main` 的完整 **33 个具名全局热键**目录（17 截图录屏贴图 + 14 核心效率浮层 + 2 手势回显）。
pub const NAMED_GLOBAL_HOTKEY_CATALOG: [NamedHotkeySpec; 33] = [
    // ── 1. 截图与录屏/贴图域 (17) ────────────────────────────────────────────
    NamedHotkeySpec {
        name: "Screenshot",
        default_shortcut: "F1",
        feature_group: HotkeyFeatureGroup::Screenshot,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Repeat Last Capture",
        default_shortcut: "Shift+F1",
        feature_group: HotkeyFeatureGroup::Screenshot,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Delayed Capture",
        default_shortcut: "",
        feature_group: HotkeyFeatureGroup::Screenshot,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Quick Fullscreen Capture",
        default_shortcut: "",
        feature_group: HotkeyFeatureGroup::Screenshot,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Quick Window Capture",
        default_shortcut: "",
        feature_group: HotkeyFeatureGroup::Screenshot,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Record",
        default_shortcut: "Alt+Shift+R",
        feature_group: HotkeyFeatureGroup::Recording,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Quick Fullscreen Record",
        default_shortcut: "",
        feature_group: HotkeyFeatureGroup::Recording,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Record Pause",
        default_shortcut: "Ctrl+Shift+P",
        feature_group: HotkeyFeatureGroup::Recording,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Record Snapshot",
        default_shortcut: "Ctrl+Shift+S",
        feature_group: HotkeyFeatureGroup::Recording,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "OCR",
        default_shortcut: "Alt+Shift+O",
        feature_group: HotkeyFeatureGroup::Ocr,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Pin Toggle",
        default_shortcut: "Ctrl+Alt+Shift+X",
        feature_group: HotkeyFeatureGroup::Pin,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Pin Paste",
        default_shortcut: "F3",
        feature_group: HotkeyFeatureGroup::Pin,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Pin Undo Close",
        default_shortcut: "Shift+F3",
        feature_group: HotkeyFeatureGroup::Pin,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Pin Hide All",
        default_shortcut: "Ctrl+Alt+Shift+H",
        feature_group: HotkeyFeatureGroup::Pin,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Pin Arrange",
        default_shortcut: "Ctrl+Alt+Shift+G",
        feature_group: HotkeyFeatureGroup::Pin,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Mute System Audio",
        default_shortcut: "Ctrl+Alt+Shift+S",
        feature_group: HotkeyFeatureGroup::Recording,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Mute Microphone",
        default_shortcut: "Ctrl+Alt+Shift+M",
        feature_group: HotkeyFeatureGroup::Recording,
        prefer_hook: false,
    },
    // ── 2. 核心效率与浮层域 (14) ─────────────────────────────────────────────
    NamedHotkeySpec {
        name: "Toggle Search",
        default_shortcut: "Alt+Space",
        feature_group: HotkeyFeatureGroup::CoreEfficiency,
        prefer_hook: true,
    },
    NamedHotkeySpec {
        name: "Search In Current Folder",
        default_shortcut: "",
        feature_group: HotkeyFeatureGroup::CoreEfficiency,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Takeover Win+S Search",
        default_shortcut: "",
        feature_group: HotkeyFeatureGroup::CoreEfficiency,
        prefer_hook: true,
    },
    NamedHotkeySpec {
        name: "Translate Selection",
        default_shortcut: "",
        feature_group: HotkeyFeatureGroup::CoreEfficiency,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Translate In-Place",
        default_shortcut: "",
        feature_group: HotkeyFeatureGroup::CoreEfficiency,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Open Translator",
        default_shortcut: "",
        feature_group: HotkeyFeatureGroup::CoreEfficiency,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Super Panel",
        default_shortcut: "",
        feature_group: HotkeyFeatureGroup::CoreEfficiency,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Open To Do",
        default_shortcut: "",
        feature_group: HotkeyFeatureGroup::CoreEfficiency,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Quick Add Todo",
        default_shortcut: "",
        feature_group: HotkeyFeatureGroup::CoreEfficiency,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Toggle Spotlight",
        default_shortcut: "",
        feature_group: HotkeyFeatureGroup::CoreEfficiency,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Toggle Clipboard",
        default_shortcut: "Alt+V",
        feature_group: HotkeyFeatureGroup::CoreEfficiency,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Paste Queue Next",
        default_shortcut: "Alt+Q",
        feature_group: HotkeyFeatureGroup::CoreEfficiency,
        prefer_hook: true,
    },
    NamedHotkeySpec {
        name: "Toggle Paste Queue Recording",
        default_shortcut: "Alt+Shift+Q",
        feature_group: HotkeyFeatureGroup::CoreEfficiency,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Paste Queue Auto-Fill Tab",
        default_shortcut: "",
        feature_group: HotkeyFeatureGroup::CoreEfficiency,
        prefer_hook: false,
    },
    // ── 3. 手势与按键回显域 (2) ──────────────────────────────────────────────
    NamedHotkeySpec {
        name: "Pause Gestures",
        default_shortcut: "Ctrl+Alt+Shift+W",
        feature_group: HotkeyFeatureGroup::GestureAndKeycast,
        prefer_hook: false,
    },
    NamedHotkeySpec {
        name: "Toggle Keycast",
        default_shortcut: "",
        feature_group: HotkeyFeatureGroup::GestureAndKeycast,
        prefer_hook: false,
    },
];

/// 扩展常量热键名与动态热键前缀目录。
pub const HOTKEY_SCREEN_ANNOTATOR: &str = "Screen Annotator";
pub const HOTKEY_QUICK_TRANSLATE_ZH_CONVERT: &str = "QuickTranslateZhConvert";
pub const HOTKEY_CONVERT_CHINESE_SCRIPT: &str = "Convert Chinese Script";
pub const HOTKEY_DIALOG_QUICK_JUMP: &str = "Dialog Quick Jump";
pub const HOTKEY_DIALOG_INLINE_SEARCH: &str = "Dialog Inline Search";
pub const HOTKEY_PREFIX_QUICK_REGION: &str = "Quick Region Capture ";
pub const HOTKEY_PREFIX_WORKFLOW: &str = "Workflow ";
pub const HOTKEY_PREFIX_WINDOWKIT: &str = "WindowKit: ";
pub const EXTENDED_NAMED_HOTKEY_NAMES: &[&str] = &[
    HOTKEY_SCREEN_ANNOTATOR,
    HOTKEY_QUICK_TRANSLATE_ZH_CONVERT,
    HOTKEY_CONVERT_CHINESE_SCRIPT,
    HOTKEY_DIALOG_QUICK_JUMP,
    HOTKEY_DIALOG_INLINE_SEARCH,
];

/// 返回简繁转换热键名称的双向别名（`"Convert Chinese Script"` <-> `"QuickTranslateZhConvert"`）。
#[inline]
pub fn named_hotkey_zh_convert_peer(name: &str) -> Option<&'static str> {
    let trimmed = name.trim();
    if trimmed == HOTKEY_QUICK_TRANSLATE_ZH_CONVERT {
        Some(HOTKEY_CONVERT_CHINESE_SCRIPT)
    } else if trimmed == HOTKEY_CONVERT_CHINESE_SCRIPT {
        Some(HOTKEY_QUICK_TRANSLATE_ZH_CONVERT)
    } else {
        None
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn is_extended_vk_keeps_classic_navigation_and_right_modifier_keys() {
        for vk in [
            0x21, 0x22, 0x23, 0x24, 0x25, 0x26, 0x27, 0x28, 0x2C, 0x2D, 0x2E, 0x5B, 0x5C,
            0x5D, 0x6F, 0x90, 0xA3, 0xA5,
        ] {
            assert!(is_extended_vk(vk), "VK 0x{vk:02X} should stay extended");
        }
    }

    #[test]
    fn is_extended_vk_covers_volume_and_media_keys() {
        for vk in [
            VK_VOLUME_MUTE,
            VK_VOLUME_DOWN,
            VK_VOLUME_UP,
            VK_MEDIA_NEXT_TRACK,
            VK_MEDIA_PREV_TRACK,
            VK_MEDIA_STOP,
            VK_MEDIA_PLAY_PAUSE,
        ] {
            assert!(is_extended_vk(vk), "VK 0x{vk:02X} must carry KEYEVENTF_EXTENDEDKEY");
        }
    }

    #[test]
    fn is_extended_vk_excludes_alphanumeric_and_left_modifier_keys() {
        for range in [
            0x30u32..=0x39, // 0-9
            0x41..=0x5A,    // A-Z（含与 VK_VOLUME_UP 扫描码 0x30 冲突的字母 B）
            0x60..=0x69,    // Numpad 0-9
            0x70..=0x7B,    // F1-F12
        ] {
            for vk in range {
                assert!(!is_extended_vk(vk), "VK 0x{vk:02X} must not be extended");
            }
        }
        for vk in [0x08, 0x09, 0x0D, 0x1B, 0x20, 0xA0, 0xA2, 0xA4] {
            // Backspace / Tab / Enter / Esc / Space / LShift / LCtrl / LAlt
            assert!(!is_extended_vk(vk), "VK 0x{vk:02X} must not be extended");
        }
    }
}
