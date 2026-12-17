// ─────────────────────────────────────────────────────────────────────────────
// core/constants.rs — Tools3000 WindowKit 全局常量、消息契约与安全门限定义
// ─────────────────────────────────────────────────────────────────────────────

use windows::Win32::UI::WindowsAndMessaging::WM_APP;

/// 当前引擎版本号（编译期直读 Cargo.toml，与 VERSION / window_kit.rc / window_kit.manifest 单一事实源自动对齐）
pub const APP_VERSION: &str = env!("CARGO_PKG_VERSION");

/// 宿主通讯隐藏控制窗口类名（供 Tools3000.exe 通过 FindWindowW 精准定位并 PostMessageW）
pub const CONTROL_WINDOW_CLASS: &str = "Tools3000_WindowKit_Control";

/// 自身所有辅助覆盖窗口类名（窗口过滤器必须永久跳过）
pub const QUICK_SWITCH_WINDOW_CLASS: &str = "Tools3000_WindowKit_QuickSwitch";
pub const SNAP_ZONES_WINDOW_CLASS: &str = "Tools3000_WindowKit_SnapZones";
pub const LAYOUT_EDITOR_WINDOW_CLASS: &str = "Tools3000_WindowKit_LayoutEditor";
pub const WORKSPACE_CAPTURE_FRAME_CLASS: &str = "Tools3000_WindowKit_CaptureFrame";
pub const WORKSPACE_HUB_WINDOW_CLASS: &str = "Tools3000_WindowKit_WorkspaceHub";
pub const PIN_BORDER_WINDOW_CLASS: &str = "Tools3000_WindowKit_PinBorder";
pub const FOCUS_BORDER_WINDOW_CLASS: &str = "Tools3000_WindowKit_FocusBorder";

/// 宿主隐藏消息窗口类名与自定义回调消息（用于编辑器/工作区摆拍捕获/工作区对话框跳转零阻塞回传）
pub const HOST_MESSAGE_WINDOW_CLASS: &str = "Tools3000_MessageWindow";
pub const HOST_EDITOR_RESULT_MSG_NAME: &str = "Tools3000_WindowKit_EditorResult";
pub const HOST_WORKSPACE_CAPTURE_RESULT_MSG_NAME: &str = "Tools3000_WindowKit_WorkspaceCaptureResult";
pub const HOST_QUICKSWITCH_BOUNDS_MSG_NAME: &str = "Tools3000_WindowKit_QuickSwitchBounds";
pub const HOST_WORKSPACE_DIALOG_JUMP_MSG_NAME: &str = "Tools3000_WindowKit_WorkspaceDialogJump";
pub const HOST_OPEN_WORKSPACE_MANAGER_MSG_NAME: &str = "Tools3000_WindowKit_OpenWorkspaceManager";
pub const HOST_ALWAYS_ON_TOP_RESULT_MSG_NAME: &str = "Tools3000_WindowKit_AlwaysOnTopResult";

/// AlwaysOnTop 切换结果状态码（HOST_ALWAYS_ON_TOP_RESULT_MSG_NAME 的 WPARAM 契约，与 C++ WindowKitController 1:1 对齐）
pub const AOT_RESULT_PINNED: usize = 1;
pub const AOT_RESULT_UNPINNED: usize = 2;
pub const AOT_RESULT_FAILED_PERMISSION: usize = 3;

/// 控制窗口自定义消息契约（宿主 <-> WindowKit）
pub const WM_WK_RELOAD_CONFIG: u32 = WM_APP + 1;
pub const WM_WK_EXECUTE_ACTION: u32 = WM_APP + 2;
pub const WM_WK_SET_MUTED_FLAGS: u32 = WM_APP + 3;
pub const WM_WK_GRACEFUL_SHUTDOWN: u32 = WM_APP + 4;

/// 内部异步钩子转发消息（确保 WH_KEYBOARD_LL / WH_MOUSE_LL 严格亚毫秒无阻塞）
pub const WM_WK_INTERNAL_ALT_TAB: u32 = WM_APP + 100;
pub const WM_WK_INTERNAL_ALT_RELEASED: u32 = WM_APP + 101;
pub const WM_WK_INTERNAL_ALT_DRAG_EVENT: u32 = WM_APP + 102;
pub const WM_WK_INTERNAL_OPACITY_WHEEL: u32 = WM_APP + 103;
pub const WM_WK_INTERNAL_TRAY_CALLBACK: u32 = WM_APP + 104;
pub const WM_WK_INTERNAL_SNAP_RIGHT_CLICK: u32 = WM_APP + 106;
pub const WM_WK_INTERNAL_WORKSPACE_DONE: u32 = WM_APP + 109;
pub const WM_WK_INTERNAL_EDITOR_EVENT: u32 = WM_APP + 110;
pub const WM_WK_INTERNAL_WORKSPACE_PROGRESS: u32 = WM_APP + 113;
pub const WM_WK_INTERNAL_SLINT_EVENT: u32 = WM_APP + 114;
pub const WM_WK_INTERNAL_QS_KEY: u32 = WM_APP + 115;
pub const WM_WK_INTERNAL_QS_OUTSIDE_CLICK: u32 = WM_APP + 116;
pub const WM_WK_INTERNAL_SNAP_CYCLE_LAYOUT: u32 = WM_APP + 117;

/// WM_WK_EXECUTE_ACTION (WM_APP + 2) 的 wParam 动作编码契约
pub const ACTION_TOGGLE_ALWAYS_ON_TOP: usize = 1;
pub const ACTION_OPACITY_UP: usize = 2;
pub const ACTION_OPACITY_DOWN: usize = 3;
pub const ACTION_OPACITY_RESET: usize = 4;
pub const ACTION_MOVE_NEXT_ZONE: usize = 5;
pub const ACTION_MOVE_PREV_ZONE: usize = 6;
pub const ACTION_MOVE_ZONE_INDEX: usize = 7;
pub const ACTION_RESTORE_FROM_ZONE: usize = 8;
pub const ACTION_RESCUE_OFFSCREEN_WINDOWS: usize = 9;
pub const ACTION_MOVE_NEXT_MONITOR: usize = 10;
pub const ACTION_MINIMIZE_TO_TRAY: usize = 11;
pub const ACTION_RESTORE_ALL_TRAY: usize = 12;
pub const ACTION_OPEN_QUICK_SWITCH: usize = 13;
pub const ACTION_CAPTURE_WORKSPACE: usize = 14;
pub const ACTION_LAUNCH_WORKSPACE: usize = 15;
pub const ACTION_IMPORT_POWERTOYS_ZONES: usize = 16;
pub const ACTION_QUERY_MONITORS: usize = 17;
pub const ACTION_QUERY_RUNTIME_STATS: usize = 18;
pub const ACTION_SHOW_ZONES_PREVIEW: usize = 19;
pub const ACTION_OPEN_LAYOUT_EDITOR: usize = 20;
pub const ACTION_APPLY_LAYOUT_HOTKEY_DIGIT: usize = 21;
pub const ACTION_START_WORKSPACE_CAPTURE: usize = 22;
pub const ACTION_PREVIEW_BORDER_STYLE: usize = 23;
pub const ACTION_OPEN_LAYOUT_EDITOR_DIRECT: usize = 24;
pub const ACTION_APPLY_LAYOUT_BY_ID: usize = 25;
pub const ACTION_OPEN_WORKSPACE_HUB: usize = 26;
pub const ACTION_LAUNCH_WORKSPACE_ITEM: usize = 27;

/// 静音标志位（WM_APP + 3 的 wParam 位掩码）
pub const MUTED_FLAG_FULLSCREEN: usize = 1 << 0;
pub const MUTED_FLAG_REMOTE: usize = 1 << 1;

/// 我方前台破锁掩码脉冲（SendInput）专属 dwExtraInfo 标识（"T3FG"），
/// 供低级键盘钩子精确甄别自身注入键与第三方改键工具/外设宏发出的合法注入按键。
pub const SYNTHETIC_FG_UNLOCK_EXTRA_TAG: usize = 0x5433_4647;
/// Alt 菜单栏 / WinUI 3 AccessKey(KeyTips) 无害抑制掩码虚键码（Microsoft winuser.h Unassigned 0xE8）：
/// 兼容传统 Win32 SC_KEYMENU 与 Windows 11 新版记事本 WinUI 3 AccessKeyManager，且不带修饰语义（绝不误触双击 Ctrl/切输入法）。
pub const VK_ALT_MENU_SUPPRESS_MASK: u16 = 0xE8;
/// 左 Alt 硬件扫描码（用于 SendInput 合成规范左 Alt 前台破锁脉冲）
pub const SCAN_CODE_LMENU: u16 = 0x38;
/// 合成左 Alt 前台破锁脉冲排空屏障最大等待时长（毫秒），等待低级钩子确认本轮 LAlt UP 退场后再切前台，杜绝跨窗劈裂
pub const SYNTHETIC_ALT_UNLOCK_DRAIN_MAX_MS: u64 = 25;
/// SetForegroundWindow 返回 TRUE 后等待 WinUI 3 / 跨进程前景异步落稳的最大确认时长（毫秒），杜绝误判失败后多余降级 AttachThreadInput
pub const FOREGROUND_ACTIVATION_SETTLE_MAX_MS: u64 = 15;

/// 定时器标识（控制窗口统一调度）
pub const TIMER_PARENT_WATCH: usize = 1001;
pub const TIMER_COLD_PATH_TRIM: usize = 1002;
pub const TIMER_SNAP_DRAG_POLL: usize = 1003;
pub const TIMER_ZONES_PREVIEW_HIDE: usize = 1004;
pub const TIMER_BORDER_RECONCILE: usize = 1005;
/// 按需驱动的 60~120Hz 丝滑动效帧定时器（仅存在活跃过渡动画时运行，收敛立即 KillTimer 保持静止 0% CPU）
pub const TIMER_ANIMATION_FRAME: usize = 1006;
/// 显示器热插拔/分辨率变更防抖定时器（防 Windows 单次插屏连发多条 WM_DISPLAYCHANGE）
pub const TIMER_DISPLAY_CHANGE_DEBOUNCE: usize = 1007;
/// FocusBorder / AlwaysOnTop 设置调参即时预览自动收起定时器
pub const TIMER_BORDER_PREVIEW_HIDE: usize = 1008;
/// Workspaces 启动进度浮窗自动收起定时器
pub const TIMER_WORKSPACE_PROGRESS_HIDE: usize = 1009;
/// Slint 隐藏窗口池冷态深度回收定时器（闲置 25s 后彻底 Drop 释放软件渲染大帧缓冲）
pub const TIMER_SLINT_IDLE_PURGE: usize = 1010;
/// QuickSwitch 延迟显窗一次性定时器（轻点 Alt+Tab <120ms 零闪屏直通乒乓快切 A <-> B）
pub const TIMER_QS_REVEAL: usize = 1011;

/// 定时器周期与安全超时门限（严禁魔术字面量）
pub const PARENT_WATCH_INTERVAL_MS: u32 = 1000;
pub const COLD_PATH_TRIM_DELAY_MS: u32 = 2000;
pub const SLINT_IDLE_PURGE_DELAY_MS: u32 = 25_000;
/// QuickSwitch 延迟显窗阈值（毫秒）：低于此阈值松开 Alt 跳过弹窗与 48 图标解码，<5ms 无闪直切上一窗口
pub const QS_REVEAL_DELAY_MS: u32 = 120;
/// QuickSwitch Alt 释放防卡死看门狗最小宽限期（毫秒）与连续抬起确认帧数（4 帧 × 12ms ≈ 48ms）
pub const QS_ALT_UP_WATCHDOG_MIN_ELAPSED_MS: u128 = 90;
pub const QS_ALT_UP_WATCHDOG_TICKS: u8 = 4;
/// 原生 Windows Alt+Tab 会话级黏滞透传标志的陈旧态安全自愈宽限窗（毫秒）：
/// 仅当物理与异步 Alt 均已确认抬起（如 UAC/安全桌面吞掉 Alt UP）且超过该宽限窗时自动复位，杜绝会话永久卡死。
pub const NATIVE_ALT_TAB_STALE_HEAL_MS: u32 = 120;
/// 守护定时器检测到单调/系统时钟跳变超过该秒数时自动自愈重挂低级输入钩子
pub const HOOK_WATCH_CLOCK_JUMP_SECS: u64 = 5;
pub const SNAP_DRAG_POLL_INTERVAL_MS: u32 = 12;
pub const ANIMATION_FRAME_INTERVAL_MS: u32 = 12;
pub const BORDER_RECONCILE_INTERVAL_MS: u32 = 120;
pub const DISPLAY_CHANGE_DEBOUNCE_MS: u32 = 250;
pub const BORDER_STYLE_PREVIEW_MS: u32 = 1200;
pub const FOREIGN_SEND_TIMEOUT_MS: u32 = 100;
pub const WORKSPACE_MATCH_TIMEOUT_MS: u64 = 8000;
pub const WORKSPACE_POLL_INTERVAL_MS: u64 = 150;
/// 工作区启动期间对 EVENT_OBJECT_SHOW (rememberLastZone / centerNewWindows) 的额外宽限抑制时长（毫秒）
pub const WORKSPACE_LAUNCH_SUPPRESSION_GRACE_MS: u64 = 2500;
/// 工作区窗口安置后稳态复核阶段时间点与允许像素容差（专治 Electron/浏览器冷启自我复位）
pub const WORKSPACE_POST_VERIFY_STAGE1_MS: u64 = 350;
pub const WORKSPACE_POST_VERIFY_STAGE2_MS: u64 = 850;
pub const WORKSPACE_POST_VERIFY_TOLERANCE_PX: i32 = 8;
/// 工作区捕获严格分区贴合判定阈值（防止普通自由摆放窗口被巧合 IoU 误绑 SnapZones 槽位）
pub const STRICT_ZONE_MATCH_MIN_IOU: f64 = 0.94;
pub const STRICT_ZONE_MATCH_MAX_EDGE_DIFF_PX: i32 = 16;

/// 动效时长与物理阻尼参数（对标原生桌面丝滑体验）
pub const ANIM_SNAP_OVERLAY_FADE_MS: f32 = 110.0;
/// 滚轮切换分屏布局后顶部名称微晶浮标停留与淡出时长（合计 1.6s）
pub const SNAP_LAYOUT_INDICATOR_HOLD_MS: f32 = 1320.0;
pub const SNAP_LAYOUT_INDICATOR_FADE_MS: f32 = 280.0;
pub const ANIM_AOT_PULSE_MS: f32 = 230.0;
pub const SNAP_UNSNAP_RESTORE_DRAG_PX: i32 = 18;
pub const SNAP_TOP_EDGE_CANCEL_PX: i32 = 160;

/// 日志与文件轮转上限
pub const LOG_MAX_FILE_BYTES: u64 = 5 * 1024 * 1024;
pub const LOG_FILE_NAME: &str = "window_kit.log";
pub const LOG_BACKUP_FILE_NAME: &str = "window_kit.log.1";

/// 数据交互输出文件名（位于 --config 同目录）
pub const FILE_CAPTURE_WORKSPACE: &str = "window_kit_capture.json";
pub const FILE_ACTION_PAYLOAD: &str = "window_kit_action.json";
pub const FILE_IMPORT_POWERTOYS: &str = "window_kit_import.json";
pub const FILE_QUERY_MONITORS: &str = "window_kit_monitors.json";
pub const FILE_RUNTIME_STATS: &str = "window_kit_stats.json";
pub const FILE_LAYOUT_EDITOR_RESULT: &str = "window_kit_layout_editor_result.json";
pub const FILE_WORKSPACE_CAPTURE_RESULT: &str = "window_kit_workspace_capture_result.json";
pub const FILE_QUICKSWITCH_BOUNDS_RESULT: &str = "window_kit_quickswitch_bounds.json";
pub const FILE_WORKSPACE_DIALOG_JUMP: &str = "window_kit_workspace_dialog_jump.json";

/// 崩溃安全兜底数组容量（最多同时恢复 64 个最小化到托盘的用户窗口）
pub const MAX_TRAY_RECOVERY_SLOTS: usize = 64;

/// 最小化到托盘图标 UID 起始值
pub const TRAY_ICON_UID_BASE: u32 = 41000;

/// 界面字体族单一事实源（与 Tools3000 全局排版规范一致）
pub const FONT_UI_FAMILY: &str = "Segoe UI Variable Text";
pub const FONT_UI_FALLBACK: &str = "Microsoft YaHei UI";
pub const FONT_MONO_FAMILY: &str = "Cascadia Mono";

/// 默认透明度约束
pub const OPACITY_MIN_PERCENT_FLOOR: u8 = 20;
pub const OPACITY_MAX_PERCENT: u8 = 100;
pub const OPACITY_DEFAULT_STEP: u8 = 10;

/// 视觉与交互边界参数（逻辑 DIP）
pub const SNAP_MULTI_ZONE_EDGE_THRESHOLD_PX: i32 = 28;
pub const SNAP_TOP_EDGE_TRIGGER_PX: i32 = 10;
pub const ALT_DRAG_MIN_WINDOW_WIDTH: i32 = 160;
pub const ALT_DRAG_MIN_WINDOW_HEIGHT: i32 = 100;
