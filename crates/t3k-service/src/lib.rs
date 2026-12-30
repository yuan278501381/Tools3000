//! `t3k-service` — Tools3000 纯 Rust 2024 Windows 搜索服务与 NTFS MFT/USN 实时索引引擎。
//!
//! 架构分层：
//! - `cli`：命令行与环境变量解析、隔离端点裁决、`--ifilter-worker` 极速拦截；
//! - `lifecycle`：SCM `DEMAND_START` / WTS 会话注销停服 / 6000ms 硬关机看门狗 / 三档内存策略 / HDD 零驱逐；
//! - `ipc`：4B 小端分帧协议 / 内核令牌模拟鉴权 / 跨账户隔离 / 外部 CLI/MCP 只读防线 / 25 Action 分发；
//! - `index`：40B `StoredFileRecord` / 双轨池 / 只读基线+CoW Delta / `EASYDB03` & `EASYDL01` / MFT+USN / 敏感路径守卫；
//! - `query`：22 过滤器 + 7 宏 + 零 FFI Thompson NFA 正则核 / 按 `client_sid` 分桶的视口、取消与历史 / 跨卷防侧信道判重；
//! - `content`：直调 `tools3000_content_rs` SIMD 核 / `flate2` 压缩 LRU / 纯内存多格式提取 / `#540` 进程外 IFilter 隔离。

pub mod cli;
pub mod content;
pub mod index;
pub mod ipc;
pub mod lifecycle;
pub mod query;
pub mod win_utils;
