//! `t3k-protocol` 不可变协议常量、安全上限与命名约定 (SSOT)。

/// 协议版本号。
pub const PROTOCOL_VERSION: &str = "1.7.25";

/// MCP 默认协议版本。
pub const MCP_PROTOCOL_VERSION: &str = "2025-03-26";

/// MCP 服务标识名称。
pub const MCP_SERVER_NAME: &str = "tools3000-mcp";

/// 统一控制信封最大帧字节数（32 MiB）。
pub const MAX_CONTROL_FRAME_BYTES: usize = 32 * 1024 * 1024;

/// CLI 控制请求默认上限（1 MiB）。
pub const MAX_CLI_REQUEST_BYTES: usize = 1024 * 1024;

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
