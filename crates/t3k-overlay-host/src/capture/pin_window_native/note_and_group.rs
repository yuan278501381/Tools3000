//! 贴图备注弹窗与分组管理栏兼容门面 (`pin_window_native/note_and_group.rs`)。
//!
//! 实现已拆分为高内聚子模块 `note_popup.rs` 与 `group_bar.rs`（严控单文件长度 <= 2200 行），
//! 本模块保留全部原公开符号重导出，确保外部调用方（含 `visual_snapshot.rs`、`ledger_sync.rs`）100% 零破坏。

#[allow(unused_imports)]
pub use super::group_bar::{
    begin_group_inline_rename, refresh_global_group_bar_window, refresh_global_group_bar_window_ex,
    refresh_global_group_bar_window_fast, sync_pin_group_bar_window,
    trigger_global_group_bar_transient_peek,
};
#[allow(unused_imports)]
pub(crate) use super::group_bar::{
    GroupChip, GroupChipAction, draw_pin_group_bar_scene_d2d, layout_group_bar_chips,
};
#[allow(unused_imports)]
pub use super::note_popup::{
    activate_pin_note_popup_window, activate_pin_text_replace_edit_popup,
    hide_pin_text_replace_edit_popup, mark_pin_note_popup_closed,
    mark_pin_text_replace_edit_popup_closed, prepare_pin_note_popup_window,
    prepare_pin_text_replace_edit_popup, show_pin_note_popup_window,
    show_pin_text_replace_edit_popup, sync_pin_note_caption_window,
    sync_pin_note_caption_window_ex, sync_pin_note_caption_window_fast,
};
#[allow(unused_imports)]
pub(crate) use super::note_popup::{
    draw_pin_note_caption_scene_d2d, pin_note_caption_wnd_proc_pub,
    sync_pin_note_caption_window_fast_batch_ctx, sync_pin_note_caption_window_fast_with_work,
};
