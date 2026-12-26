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
pub const DEFAULT_EXTERNAL_STALE_THRESHOLD_MS: u64 = 3000;
pub const AUTO_REINSTALL_COOLDOWN_MS: u64 = 5000;
pub const HOOK_SLOW_CALLBACK_WARN_MS: u64 = 50;
pub const HOOK_DOWNSTREAM_SLOW_DEBUG_MS: u64 = 200;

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
