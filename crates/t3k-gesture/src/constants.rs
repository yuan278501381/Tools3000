//! `t3k-gesture` 领域不可变常量定义（严禁使用 `MOD_CTRL` 等 Windows 宏冲突名）。

/// 模块唯一标识符与配置指针。
pub const GESTURE_MODULE_ID: &str = "gesture";
pub const GESTURE_I18N_NAMESPACE: &str = "gesture";
pub const GESTURE_CONFIG_POINTER: &str = "/gesture";
pub const HOTCORNER_CONFIG_POINTER: &str = "/gesture/hotCorners";
pub const GESTURE_CONFIG_SCHEMA_VERSION: u32 = 1;

/// 32 点定长形状重采样点数（栈上固定数组，保障热路径零堆分配）。
pub const GESTURE_SHAPE_SAMPLE_COUNT: usize = 32;
/// 自由形状协议前缀。
pub const GESTURE_SHAPE_CODE_PREFIX: &str = "SHAPE:";
pub const DEFAULT_NAMED_SHAPE_MATCH_THRESHOLD: i32 = 72;
/// 方向曲线相似度默认阈值（1:1 对齐 `v1.7.25` `GestureEngine.h:525` `m_shapeMatchThreshold = 75`）。
pub const DEFAULT_SHAPE_MATCH_THRESHOLD: i32 = 75;
pub const MAX_CUSTOM_GESTURE_SHAPES: usize = 64;

/// 轨迹点缓冲硬上限（预分配 4096 点，超限时原地 2x 保极值降采样）。
pub const MAX_GESTURE_POINTS: usize = 4096;
/// 1000Hz–8000Hz 热路径环形采样槽容量（固定 256 槽，2 的幂）。
pub const HIGH_RATE_SAMPLE_RING_CAP: usize = 256;

/// 物理刷新率边界与默认微自旋预算（微秒）。
pub const MIN_DISPLAY_REFRESH_HZ: u32 = 60;
pub const DEFAULT_DISPLAY_REFRESH_HZ: u32 = 60;
pub const MAX_DISPLAY_REFRESH_HZ: u32 = 360;
pub const DEFAULT_MICRO_SPIN_BUDGET_US: u32 = 500;
pub const MAX_CACHED_MONITORS: usize = 8;

/// Tools3000 内部补发原生鼠标事件专属签名 ("T3KR")：用于防重放自环守卫。
pub const SELF_REINJECT_MOUSE_EXTRA_INFO: usize = 0x5433_4B52;
/// 补发点击按下与抬起间隔（毫秒，防止 Win11 WinUI 3 丢弃 0ms 同帧点击）。
pub const REINJECT_CLICK_HOLD_MS: u32 = 10;
/// `#331` SendInput 连续失败熔断滑窗、阈值与 Toast 防刷屏冷却。
pub const REINJECT_FAILURE_WINDOW_MS: u64 = 15_000;
pub const REINJECT_TRIP_THRESHOLD: u32 = 2;
pub const REINJECT_TOAST_COOLDOWN_MS: u64 = 60_000;

/// 自定义修饰键位掩码（带 `MOUSE_MOD_` 前缀，杜绝 Windows `MOD_*` 宏冲突）。
pub const MOUSE_MOD_NONE: u8 = 0;
pub const MOUSE_MOD_CTRL: u8 = 1 << 0;
pub const MOUSE_MOD_ALT: u8 = 1 << 1;
pub const MOUSE_MOD_SHIFT: u8 = 1 << 2;
pub const MOUSE_MOD_WIN: u8 = 1 << 3;

/// 空白处左键双击规范编码与阈值常量。
pub const EMPTY_SPACE_DOUBLE_CLICK_CODE: &str = "LDBL";
pub const DESKTOP_SPECIAL_PROFILE_NAME: &str = "special_desktop";
pub const TASKBAR_SPECIAL_PROFILE_NAME: &str = "special_taskbar";
pub const MIN_DOUBLE_CLICK_INTERVAL_MS: i64 = 100;
pub const MAX_DOUBLE_CLICK_INTERVAL_MS: i64 = 1_500;
pub const DEFAULT_DOUBLE_CLICK_INTERVAL_MS: i64 = 500;
pub const MIN_DOUBLE_CLICK_RADIUS_PX: i32 = 4;

/// 触发角默认防抖延迟与范围（毫秒）。
pub const DEFAULT_HOTCORNER_DELAY_MS: i32 = 300;
pub const MIN_HOTCORNER_DELAY_MS: i32 = 100;
pub const MAX_HOTCORNER_DELAY_MS: i32 = 2_000;
pub const HOTCORNER_HOTKEY_PREFIX: &str = "keys:";
pub const HOTCORNER_BUILTIN_PREFIX: &str = "builtin:";
pub const HOTCORNER_RUN_PREFIX: &str = "run:";
pub const HOTCORNER_SHELL_PREFIX: &str = "shell:";
pub const HOTCORNER_LUA_PREFIX: &str = "lua:";

/// 局部最小包围盒默认安全外扩边距（逻辑像素，容纳描边与发光羽化）。
pub const DEFAULT_TRAIL_BOUNDS_PADDING_DP: f64 = 24.0;
pub const DEFAULT_SPATIAL_MIN_EDGE_DP: i32 = 44;
pub const DEFAULT_SPATIAL_PADDING_DP: i32 = 6;

/// `gesture.*` 与 `hotcorner.*` RPC 方法名常量。
pub const RPC_GESTURE_TOGGLE_PAUSE: &str = "gesture.togglePause";
pub const RPC_GESTURE_GET_PROFILES: &str = "gesture.getProfiles";
pub const RPC_GESTURE_GET_STATE: &str = "gesture.getState";
pub const RPC_GESTURE_GET_SETTINGS: &str = "gesture.getSettings";
pub const RPC_GESTURE_GET_STATUS: &str = "gesture.getStatus";
pub const RPC_GESTURE_PAUSE_FOR_MINUTES: &str = "gesture.pauseForMinutes";
pub const RPC_GESTURE_IGNORE_NEXT: &str = "gesture.ignoreNext";
pub const RPC_GESTURE_EXPORT_PROFILE: &str = "gesture.exportProfile";
pub const RPC_GESTURE_IMPORT_PROFILE: &str = "gesture.importProfile";
pub const RPC_GESTURE_LIST_SHAPES: &str = "gesture.listShapes";
pub const RPC_GESTURE_SAVE_CUSTOM_SHAPE: &str = "gesture.saveCustomShape";
pub const RPC_GESTURE_DELETE_CUSTOM_SHAPE: &str = "gesture.deleteCustomShape";
pub const RPC_GESTURE_TEST_RECOGNIZE: &str = "gesture.testRecognize";
pub const RPC_GESTURE_UPDATE_SETTINGS: &str = "gesture.updateSettings";
pub const RPC_GESTURE_UPDATE_PROFILE: &str = "gesture.updateProfile";
pub const RPC_GESTURE_SET_TRIGGER_STATE: &str = "gesture.setTriggerState";
pub const RPC_GESTURE_SET_TRIGGER_BATCH: &str = "gesture.setTriggerBatch";
pub const RPC_GESTURE_REORDER_MAPPINGS: &str = "gesture.reorderMappings";
pub const RPC_GESTURE_SET_PAUSED: &str = "gesture.setPaused";
pub const RPC_GESTURE_SET_RECORDING_MODE: &str = "gesture.setRecordingMode";
pub const RPC_GESTURE_START_SCREEN_RECORD: &str = "gesture.startScreenRecord";
pub const RPC_GESTURE_CANCEL_SCREEN_RECORD: &str = "gesture.cancelScreenRecord";
pub const RPC_GESTURE_GET_SCOPE_RULES: &str = "gesture.getScopeRules";
pub const RPC_GESTURE_UPDATE_SCOPE_RULES: &str = "gesture.updateScopeRules";
pub const RPC_GESTURE_RESET_DEFAULT_PRESETS: &str = "gesture.resetDefaultPresets";
pub const RPC_HOTCORNER_GET_SETTINGS: &str = "hotcorner.getSettings";
pub const RPC_HOTCORNER_UPDATE_SETTINGS: &str = "hotcorner.updateSettings";
