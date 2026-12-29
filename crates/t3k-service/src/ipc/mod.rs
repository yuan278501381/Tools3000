//! 命名管道分帧协议、内核令牌鉴权、外部只读纵深防线、25 Action 路由分发与多 worker 服务端。

pub mod auth;
pub mod dispatch;
pub mod folder_handlers;
pub mod protocol;
pub mod search_content_exec;
pub mod search_exec;
pub mod server;
