//! `t3k-protocol` 不可变协议常量、安全上限与命名约定 (SSOT)。

/// 协议版本号（随 Workspace 版本自动同步）。
pub const PROTOCOL_VERSION: &str = env!("CARGO_PKG_VERSION");

/// MCP 默认协议版本。
pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";

/// MCP 服务标识名称。
pub const MCP_SERVER_NAME: &str = "tools3000-mcp";

/// 长度前缀占用的字节数（4 字节小端 `u32`）。
pub const FRAME_HEADER_SIZE: usize = 4;

/// 常规单次客户端 JSON 请求帧上限（1 MiB）。
pub const MAX_REQUEST_FRAME_BYTES: u32 = 1024 * 1024;

/// 统一控制信封最大帧字节数（32 MiB）。
pub const MAX_CONTROL_FRAME_BYTES: usize = 32 * 1024 * 1024;

/// UI 全双工管道默认帧上限（32 MiB）。
pub const MAX_UI_FRAME_BYTES: u32 = 32 * 1024 * 1024;

/// 媒体/反馈/语言包扩展载荷上限（36 MiB）。
pub const MAX_EXTENDED_BRIDGE_BYTES: u32 = 36 * 1024 * 1024;

/// 搜索服务单帧响应净荷上限（64 MiB）。
pub const MAX_SEARCH_RESPONSE_FRAME_BYTES: u32 = 64 * 1024 * 1024;

/// CLI 控制请求默认上限（1 MiB）。
pub const MAX_CLI_REQUEST_BYTES: usize = 1024 * 1024;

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

/// P1–P6 终局隔离域及 CLI 可执行文件名常量（单一事实源）。
pub const HOST_CORE_EXE_NAME: &str = "Tools3000.exe";
pub const GPUI_HOST_EXE_NAME: &str = "Tools3000_GpuiHost.exe";
pub const OVERLAY_HOST_EXE_NAME: &str = "Tools3000_Overlay.exe";
pub const WORKER_EXE_NAME: &str = "Tools3000_Worker.exe";
pub const SEARCH_SERVICE_EXE_NAME: &str = "Tools3000_Service.exe";
pub const PICASA_VIEWER_EXE_NAME: &str = "Tools3000_Picasa_Viewer.exe";
pub const CLI_EXE_NAME: &str = "tools3000-cli.exe";

/// 兼容别名：原 WindowKit 已并入 P3 `Tools3000_Overlay.exe` (`OVERLAY_HOST_EXE_NAME`)。
pub const WINDOW_KIT_EXE_NAME: &str = OVERLAY_HOST_EXE_NAME;

/// 搜索服务固定内核鉴权管道端点名 (`KernelAuth -> UserSid -> Token` 优先链首项)。
pub const KERNEL_AUTH_PIPE_NAME: &str = r"\\.\pipe\Tools3000SearchPipe_KernelAuth";
pub const USER_SID_PIPE_PREFIX: &str = "Tools3000SearchPipe_Sid_";
pub const TOKEN_PIPE_PREFIX: &str = "Tools3000SearchPipe-";
pub const PIPE_TOKEN_HEX_LENGTH: usize = 32;

/// 搜索查询请求字节数硬上限。
pub const MAX_SEARCH_QUERY_UTF8_BYTES: usize = 1024;
pub const MAX_DIALOG_PRIORITIES: usize = 32;

/// L3 待审批动作队列最大深度（防审批轰炸）。
pub const MAX_PENDING_L3_DRAFTS: usize = 5;

/// L3 审批弹窗确认按钮防误触冷静延迟（500 毫秒）。
pub const L3_APPROVAL_CALMDOWN_MS: u64 = 500;

/// L3 待审批草案默认有效期（120 秒）。
pub const DEFAULT_L3_DRAFT_TTL_MS: u64 = 120_000;

/// L1 敏感文本过滤截断安全窗口上限。
pub const L1_MAX_INSPECT_BYTES: usize = 256 * 1024;

/// Windows CLI 多实例控制管道后缀。
pub const CLI_PIPE_CHANNEL_TAG: &str = "cli";

/// Unix Domain Socket 文件扩展名。
pub const UDS_SOCKET_EXTENSION: &str = "sock";
