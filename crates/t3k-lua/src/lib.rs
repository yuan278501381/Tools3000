//! `t3k-lua` — Tools3000 本地可信 Lua 5.4 自动化脚本引擎。
//!
//! 核心能力：
//! - `permissions`：11 维细粒度权限位图（`Log`/`Url`/`Window`/`Ui`/`Keyboard`/`Mouse`/
//!   `Clipboard`/`Screen`/`Shell`/`Fs`/`Http`，`Safe`/`Standard` 预设与会话授权记忆）；
//! - `host_api`：依赖倒置 `LuaHostBridge` Trait 与纯 Rust RFC 3986 URL 编解码；
//! - `sandbox`：精简安全标准库（禁 `io`/`debug`/`package`、清 `os.{execute,remove,rename,exit,tmpname,setlocale}`）、
//!   64 条 FNV-1a 字节码 LRU 缓存、每 16384 条指令超时/取消熔断钩子，以及 11 组 `t3k.*` API 注入。

pub mod constants;
pub mod host_api;
pub mod permissions;
pub mod sandbox;

pub use host_api::{
    DefaultNoopHostBridge, HttpResponse, LuaHostBridge, RgbColor, WindowToggleOutcome,
    classify_script_path_media, url_decode, url_encode,
};
pub use permissions::{
    AuthorizationDecision, AuthorizationStore, LuaPermission, ScriptContext,
    format_lua_permissions, has_permission, parse_lua_permissions,
};
pub use sandbox::{BytecodeLruCache, LuaExecutionError, compute_fnv1a_64};

#[cfg(feature = "lua-runtime")]
pub use sandbox::LuaSandboxEngine;
