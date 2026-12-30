//! `t3k-ocr` 100% 纯逻辑策略层（零 UI/GPU 句柄强耦合，支持离线确定性测试）。

pub mod compute;
pub mod dedup;
pub mod geometry;
pub mod homoglyph;
pub mod layout_xycut;
pub mod paragraph_merge;
pub mod probe_cache;
pub mod table;
pub mod translate_policy;
