#![allow(
    dead_code,
    unused_imports,
    clippy::collapsible_if,
    clippy::needless_range_loop,
    clippy::type_complexity,
    clippy::field_reassign_with_default
)]
//! 录屏、演播室与 OCR 窗口家族模块 (`studio_ocr`)。
//!
//! 包含：
//! - `recording_indicator`：`LivePassthrough` 活屏录制边框 + 悬浮控制条 + `record-encode` P4 推流；
//! - `studio_preview`：演播室预览窗口 + `#556` 毒丸崩溃恢复/三级渲染自愈 + `studio-export` P4 导出；
//! - `ocr_result`：OCR 对照工作台（InPlace / Split / Text 三视图 + `— / □ / ×` 三连控 + 500% 缩放平移）；
//! - `transient_overlay`：游离于贴图池的独立无痕原地结果浮层 + 0ms 升格常驻贴图。

pub(crate) mod glass_tooltip;
pub mod ocr_result;
pub mod recording_indicator;
pub mod studio_preview;
pub mod transient_overlay;
