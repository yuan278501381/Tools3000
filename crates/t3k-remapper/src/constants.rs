//! `t3k-remapper` 不可变常量单一事实源 (SSOT)。
//!
//! 严守避开 Windows 宏冲突铁律（使用 `REMAP_MOD_*` 与 `MOUSE_MOD_*` 前缀）。

/// 模块标识符与配置段根路径。
pub const MODULE_ID: &str = "remapper";
pub const KEYBOARD_CONFIG_SECTION: &str = "/keyboardRemapper";
pub const MOUSE_CONFIG_SECTION: &str = "/mouseRemapper";

/// 分层注入产物标记 SSOT：
/// - `TAG_REMAPPER_OUTPUT` (`"T3RO"`): 键鼠映射逻辑按键产出，不重入 Remapper，但完整参与修饰键与全局热键匹配；
/// - `TAG_REMAPPER_INTERNAL` (`"T3KR"`): 内部修饰键软释放/复原/文本回放控制注入，入口无条件硬短路。
pub const TAG_REMAPPER_OUTPUT: usize = t3k_hooks::constants::TAG_REMAPPER_OUTPUT;
pub const TAG_REMAPPER_INTERNAL: usize = t3k_hooks::constants::TAG_INTERNAL_REMAPPER;
pub const TAG_UNIT_TEST_INJECTED: usize = 0x5445_5354; // "TEST"

const _: () = assert!(TAG_REMAPPER_OUTPUT == 0x5433_524F);
const _: () = assert!(TAG_REMAPPER_INTERNAL == 0x5433_4B52);

/// 鼠标映射修饰键位掩码（避开 Windows `MOD_*` 宏名）。
pub const MOUSE_MOD_CTRL: u8 = 0x01;
pub const MOUSE_MOD_ALT: u8 = 0x02;
pub const MOUSE_MOD_SHIFT: u8 = 0x04;
pub const MOUSE_MOD_ALL: u8 = MOUSE_MOD_CTRL | MOUSE_MOD_ALT | MOUSE_MOD_SHIFT;

/// 宏序列安全上限常量。
pub const MAX_MACRO_STEPS: usize = 32;
pub const MIN_MACRO_DELAY_MS: u32 = 1;
pub const MAX_MACRO_STEP_DELAY_MS: u32 = 5000;
pub const MAX_MACRO_TOTAL_DELAY_MS: u32 = 10_000;
pub const CLIPBOARD_PASTE_THRESHOLD_CHARS: usize = 32;

/// 鼠标长按 / 双击计时边界常量（毫秒）。
pub const DEFAULT_MOUSE_LONG_PRESS_MS: u32 = 380;
pub const MIN_MOUSE_LONG_PRESS_MS: u32 = 180;
pub const MAX_MOUSE_LONG_PRESS_MS: u32 = 1500;
pub const DEFAULT_MOUSE_DOUBLE_CLICK_MS: u32 = 280;
pub const MIN_MOUSE_DOUBLE_CLICK_MS: u32 = 150;
pub const MAX_MOUSE_DOUBLE_CLICK_MS: u32 = 600;

/// 鼠标原生消息编号常量（用于零 Win32 副作用离线状态机测试）。
pub const WM_MBUTTONDOWN_MSG: u32 = 0x0207;
pub const WM_MBUTTONUP_MSG: u32 = 0x0208;
pub const WM_MOUSEHWHEEL_MSG: u32 = 0x020E;
pub const WM_XBUTTONDOWN_MSG: u32 = 0x020B;
pub const WM_XBUTTONUP_MSG: u32 = 0x020C;
pub const XBUTTON1_ID: u16 = 0x0001;
pub const XBUTTON2_ID: u16 = 0x0002;
