//! `t3k-ipc` 统一通信协议、限流上限、命名管道端点与 WindowKit 策略常量视图。
//!
//! 帧上限、可执行文件名、搜索管道前缀与 WindowKit 动作码已收敛至 `t3k-protocol` (SSOT)，
//! 此处保留重导出以维持向后兼容。

pub use t3k_protocol::constants::{
    EXTENDED_PAYLOAD_EXACT_METHODS, FRAME_HEADER_SIZE, GPUI_HOST_EXE_NAME, HOST_CORE_EXE_NAME,
    KERNEL_AUTH_PIPE_NAME, MAX_DIALOG_PRIORITIES, MAX_EXTENDED_BRIDGE_BYTES,
    MAX_REQUEST_FRAME_BYTES, MAX_SEARCH_QUERY_UTF8_BYTES, MAX_SEARCH_RESPONSE_FRAME_BYTES,
    MAX_UI_FRAME_BYTES, OVERLAY_HOST_EXE_NAME, PICASA_VIEWER_EXE_NAME, PIPE_IO_CHUNK_BYTES,
    PIPE_KERNEL_BUFFER_BYTES, PIPE_TOKEN_HEX_LENGTH, SEARCH_SERVICE_EXE_NAME, TOKEN_PIPE_PREFIX,
    USER_SID_PIPE_PREFIX, WINDOW_KIT_EXE_NAME, WORKER_EXE_NAME,
};
pub use t3k_protocol::windowkit::{
    WK_ACTION_APPLY_LAYOUT_BY_ID, WK_ACTION_APPLY_LAYOUT_HOTKEY_DIGIT,
    WK_ACTION_CAPTURE_WORKSPACE, WK_ACTION_IMPORT_POWERTOYS_ZONES, WK_ACTION_LAUNCH_WORKSPACE,
    WK_ACTION_LAUNCH_WORKSPACE_ITEM, WK_ACTION_MINIMIZE_TO_TRAY, WK_ACTION_MOVE_NEXT_MONITOR,
    WK_ACTION_MOVE_NEXT_ZONE, WK_ACTION_MOVE_PREV_ZONE, WK_ACTION_MOVE_ZONE_INDEX,
    WK_ACTION_OPACITY_DOWN, WK_ACTION_OPACITY_RESET, WK_ACTION_OPACITY_UP,
    WK_ACTION_OPEN_LAYOUT_EDITOR, WK_ACTION_OPEN_LAYOUT_EDITOR_DIRECT,
    WK_ACTION_OPEN_QUICK_SWITCH, WK_ACTION_OPEN_WORKSPACE_HUB, WK_ACTION_PREVIEW_BORDER_STYLE,
    WK_ACTION_QUERY_MONITORS, WK_ACTION_QUERY_RUNTIME_STATS, WK_ACTION_RESCUE_OFFSCREEN,
    WK_ACTION_RESTORE_ALL_TRAY, WK_ACTION_RESTORE_FROM_ZONE, WK_ACTION_SHOW_ZONES_PREVIEW,
    WK_ACTION_START_WORKSPACE_CAPTURE, WK_ACTION_TOGGLE_ALWAYS_ON_TOP,
};

pub const WINDOW_KIT_CONTROL_CLASS_NAME: &str = "Tools3000_WindowKit_Control";
pub const WM_APP_BASE: u32 = 0x8000;
pub const WINDOW_KIT_MSG_RELOAD_CONFIG: u32 = WM_APP_BASE + 1;
pub const WINDOW_KIT_MSG_EXEC_ACTION: u32 = WM_APP_BASE + 2;
pub const WINDOW_KIT_MSG_SET_MUTED_FLAGS: u32 = WM_APP_BASE + 3;
pub const WINDOW_KIT_MSG_GRACEFUL_SHUTDOWN: u32 = WM_APP_BASE + 4;

/// WindowKit 崩溃熔断器参数：30 秒滚动窗口内意外退出 > 2 次立即熔断保护宿主。
pub const WINDOW_KIT_CRASH_WINDOW_SECS: u64 = 30;
pub const WINDOW_KIT_MAX_CRASHES_IN_WINDOW: usize = 2;
pub const WINDOW_KIT_RESTART_BACKOFF_FIRST_MS: u64 = 1000;
pub const WINDOW_KIT_RESTART_BACKOFF_SECOND_MS: u64 = 3000;
pub const WINDOW_KIT_GRACEFUL_SHUTDOWN_TIMEOUT_MS: u32 = 1500;

/// WindowKit 静音标志位（bit0=全屏, bit1=远控, bit2=录制，正交原子更新互不覆盖）。
pub const WINDOW_KIT_MUTED_BIT_FULLSCREEN: u32 = 1 << 0;
pub const WINDOW_KIT_MUTED_BIT_REMOTE: u32 = 1 << 1;
pub const WINDOW_KIT_MUTED_BIT_RECORDING: u32 = 1 << 2;

/// 自启动计划任务默认目录名（临时兼容重导出，将在 W4B-M1 收口至 `t3k-system` / `t3k-app`）。
pub const AUTOSTART_TASK_FOLDER_NAME: &str = "Tools3000";
pub const AUTOSTART_TEST_MODE_ENV: &str = "TOOLS3000_TEST_MODE";
/// 开机自启注册表 Run 路径与值名（普通权限通道，Windows 任务管理器「启动应用」原生可见）。
pub const AUTOSTART_HKCU_RUN_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Run";
pub const AUTOSTART_HKCU_RUN_VALUE_NAME: &str = "Tools3000";
/// Windows 10/11 任务管理器「启动应用」启用/禁用状态键路径。
pub const AUTOSTART_STARTUP_APPROVED_RUN_SUBKEY: &str =
    r"Software\Microsoft\Windows\CurrentVersion\Explorer\StartupApproved\Run";
/// 开机自启专属命令行标识（用于主宿主识别登录自启并执行两段式错峰调度）。
pub const AUTOSTART_CLI_FLAG: &str = "--autostart";
/// Task Scheduler 登录触发延迟（ISO-8601）：3 秒轻核入托盘，避开 Explorer 初始化峰值。
pub const AUTOSTART_LOGON_DELAY_ISO8601: &str = "PT3S";
pub const AUTOSTART_LOGON_DELAY_SECONDS: u32 = 3;
/// 任务计划自定义 SDDL（已评审产品决策：允许当前交互用户非提权读取/管理自身任务）。
pub const AUTOSTART_TASK_SDDL_EVERYONE_FA: &str = "D:(A;;FA;;;WD)";

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ipc_domain_executable_constants_match_contract() {
        assert_eq!(HOST_CORE_EXE_NAME, "Tools3000.exe");
        assert_eq!(GPUI_HOST_EXE_NAME, "Tools3000_GpuiHost.exe");
        assert_eq!(OVERLAY_HOST_EXE_NAME, "Tools3000_Overlay.exe");
        assert_eq!(WINDOW_KIT_EXE_NAME, OVERLAY_HOST_EXE_NAME);
        assert_eq!(WORKER_EXE_NAME, "Tools3000_Worker.exe");
        assert_eq!(SEARCH_SERVICE_EXE_NAME, "Tools3000_Service.exe");
        assert_eq!(PICASA_VIEWER_EXE_NAME, "Tools3000_Picasa_Viewer.exe");
    }
}
