//! 剪贴板进程内强类型事件（供 `t3k-system::events::EventBus` 发布，零反向依赖）。

use std::path::PathBuf;

/// 剪贴板图片历史条目被删除或清空事件（供截图矢量 Sidecar 存储联动物理清理，零反向依赖）。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardImagesDeletedEvent {
    pub image_paths: Vec<PathBuf>,
    /// 当源文件将在删除当下被立即物理 GC 时，附带删除前预读的原始 PNG 字节，确保异步消费端绝不漏删。
    pub preloaded_png_bytes: Vec<Vec<u8>>,
}

impl ClipboardImagesDeletedEvent {
    pub fn is_empty(&self) -> bool {
        self.image_paths.is_empty() && self.preloaded_png_bytes.is_empty()
    }
}

/// 剪贴板历史列表发生增删改查后发布的轻量变更事件。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClipboardHistoryChangedEvent {
    pub reason: String,
    pub item_id: Option<u64>,
}
