//! `t3k-ipc` 统一通信协议、限流上限、命名管道端点与 WindowKit 策略常量单一事实源 (SSOT)。

/// 长度前缀占用的字节数（4 字节小端 `u32`）。
pub const FRAME_HEADER_SIZE: usize = 4;

/// 常规单次客户端 JSON 请求帧上限（1 MiB）。
pub const MAX_REQUEST_FRAME_BYTES: u32 = 1024 * 1024;

/// UI 全双工管道默认帧上限（32 MiB）。
pub const MAX_UI_FRAME_BYTES: u32 = 32 * 1024 * 1024;

/// 媒体/反馈/语言包扩展载荷上限（36 MiB）。
pub const MAX_EXTENDED_BRIDGE_BYTES: u32 = 36 * 1024 * 1024;

/// 搜索服务单帧响应净荷上限（64 MiB）。
pub const MAX_SEARCH_RESPONSE_FRAME_BYTES: u32 = 64 * 1024 * 1024;

/// 命名管道单次分块读写大小（64 KiB），屏蔽字节流拆分。
pub const PIPE_IO_CHUNK_BYTES: usize = 64 * 1024;

/// 命名管道内核缓冲区大小（64 KiB）。
pub const PIPE_KERNEL_BUFFER_BYTES: u32 = 64 * 1024;

/// 允许放宽至 36 MiB 载荷上限的方法白名单（精确匹配 + `feedback.` 前缀）。
pub const EXTENDED_PAYLOAD_EXACT_METHODS: &[&str] = &[
    "feedback.submit",
    "feedback.preview",
    "feedback.pickImageFiles",
    "feedback.pickMediaFiles",
    "feedback.readClipboardImage",
    "i18n.exportLanguagePack",
    "i18n.importLanguagePack",
];

/// 搜索服务固定内核鉴权管道端点名 (`KernelAuth -> UserSid -> Token` 优先链首项)。
pub const KERNEL_AUTH_PIPE_NAME: &str = r"\\.\pipe\Tools3000SearchPipe_KernelAuth";
pub const USER_SID_PIPE_PREFIX: &str = "Tools3000SearchPipe_Sid_";
pub const TOKEN_PIPE_PREFIX: &str = "Tools3000SearchPipe-";
pub const PIPE_TOKEN_HEX_LENGTH: usize = 32;

/// 搜索查询请求字节数硬上限。
pub const MAX_SEARCH_QUERY_UTF8_BYTES: usize = 1024;
pub const MAX_DIALOG_PRIORITIES: usize = 32;

/// P1–P6 终局隔离域可执行文件名常量（单一事实源）。
pub const HOST_CORE_EXE_NAME: &str = "Tools3000.exe";
pub const GPUI_HOST_EXE_NAME: &str = "Tools3000_GpuiHost.exe";
pub const OVERLAY_HOST_EXE_NAME: &str = "Tools3000_Overlay.exe";
pub const WORKER_EXE_NAME: &str = "Tools3000_Worker.exe";
pub const SEARCH_SERVICE_EXE_NAME: &str = "Tools3000_Service.exe";
pub const PICASA_VIEWER_EXE_NAME: &str = "Tools3000_Picasa_Viewer.exe";

/// 兼容别名：原 WindowKit 已并入 P3 `Tools3000_Overlay.exe` (`OVERLAY_HOST_EXE_NAME`)。
pub const WINDOW_KIT_EXE_NAME: &str = OVERLAY_HOST_EXE_NAME;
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

/// WindowKit 1..27 控制动作码。
pub const WK_ACTION_TOGGLE_ALWAYS_ON_TOP: usize = 1;
pub const WK_ACTION_OPACITY_UP: usize = 2;
pub const WK_ACTION_OPACITY_DOWN: usize = 3;
pub const WK_ACTION_OPACITY_RESET: usize = 4;
pub const WK_ACTION_MOVE_NEXT_ZONE: usize = 5;
pub const WK_ACTION_MOVE_PREV_ZONE: usize = 6;
pub const WK_ACTION_MOVE_ZONE_INDEX: usize = 7;
pub const WK_ACTION_RESTORE_FROM_ZONE: usize = 8;
pub const WK_ACTION_RESCUE_OFFSCREEN: usize = 9;
pub const WK_ACTION_MOVE_NEXT_MONITOR: usize = 10;
pub const WK_ACTION_MINIMIZE_TO_TRAY: usize = 11;
pub const WK_ACTION_RESTORE_ALL_TRAY: usize = 12;
pub const WK_ACTION_OPEN_QUICK_SWITCH: usize = 13;
pub const WK_ACTION_CAPTURE_WORKSPACE: usize = 14;
pub const WK_ACTION_LAUNCH_WORKSPACE: usize = 15;
pub const WK_ACTION_IMPORT_POWERTOYS_ZONES: usize = 16;
pub const WK_ACTION_QUERY_MONITORS: usize = 17;
pub const WK_ACTION_QUERY_RUNTIME_STATS: usize = 18;
pub const WK_ACTION_SHOW_ZONES_PREVIEW: usize = 19;
pub const WK_ACTION_OPEN_LAYOUT_EDITOR: usize = 20;
pub const WK_ACTION_APPLY_LAYOUT_HOTKEY_DIGIT: usize = 21;
pub const WK_ACTION_START_WORKSPACE_CAPTURE: usize = 22;
pub const WK_ACTION_PREVIEW_BORDER_STYLE: usize = 23;
pub const WK_ACTION_OPEN_LAYOUT_EDITOR_DIRECT: usize = 24;
pub const WK_ACTION_APPLY_LAYOUT_BY_ID: usize = 25;
pub const WK_ACTION_OPEN_WORKSPACE_HUB: usize = 26;
pub const WK_ACTION_LAUNCH_WORKSPACE_ITEM: usize = 27;

/// 自启动计划任务默认目录名。
pub const AUTOSTART_TASK_FOLDER_NAME: &str = "Tools3000";
pub const AUTOSTART_TEST_MODE_ENV: &str = "TOOLS3000_TEST_MODE";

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
