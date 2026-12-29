//! 查询解析、按 SID 分桶的取消代次、虚拟视口、重复文件引擎、多核并行扫描与多用户隔离历史记录。

pub mod cancellation;
pub mod duplicate;
pub mod expression;
pub mod expression_parsers;
pub mod history;
pub mod parallel_scan;
pub mod thread_pool;
pub mod viewport;
