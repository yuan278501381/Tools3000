//! 扩展 SDK 不可变规则常量（杜绝魔术字面量，全大写蛇形命名）。

/// 当前扩展契约主版本号（用于未来 Sidecar / 外部扩展握手协商）。
pub const EXTENSION_SDK_API_VERSION: u32 = 1;

/// 模块标识符允许的最大字符长度。
pub const MAX_MODULE_ID_LEN: usize = 64;

/// RPC 方法名允许的最大字符长度。
pub const MAX_RPC_METHOD_LEN: usize = 128;

/// 配置段根路径必须以 `/` 开头（兼容既有 Tools3000 JSON Pointer 配置格式）。
pub const CONFIG_SECTION_PREFIX: char = '/';
