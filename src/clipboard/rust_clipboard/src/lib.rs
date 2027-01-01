// ─────────────────────────────────────────────────────────────────────────────
// lib.rs — Tools3000 轻量持久化剪贴板管理 Rust 内核 (tools3000_clipboard_rs)
// ─────────────────────────────────────────────────────────────────────────────

pub mod dedup;
pub mod ffi;
pub mod model;
pub mod pin_order;
pub mod storage;
pub mod store;
pub mod trash;
#[cfg(test)]
mod note_tests;

use std::ffi::c_void;

/// 刷新指定历史条目的 updated_ms 并重新排序浮顶至未固定区第 1 位。
/// - `handle`：兼容句柄槽位（单实例全局存储传 null 即可）
/// - `id`：历史条目 ID
/// - `now_ms`：显式时间戳（传 0 时自动采用当前单调递增毫秒时间戳）
///
/// 返回 `1` 表示成功，`0` 表示条目不存在或存储未初始化。
#[unsafe(no_mangle)]
pub extern "C" fn t3k_clip_touch_item(_handle: *mut c_void, id: u64, now_ms: u64) -> i32 {
    if id == 0 {
        return 0;
    }
    if store::touch_active_store_item(id, now_ms) {
        1
    } else {
        0
    }
}

pub use ffi::{
    t3k_clipboard_export_filtered_json, t3k_clipboard_free_string,
    t3k_clipboard_import_filtered_json,
};

/// 动态配置剪贴板存储层去重开关（默认启用；支持在 `t3k_clip_init` 前后任意时机调用）。
#[unsafe(no_mangle)]
pub extern "C" fn t3k_clip_set_dedup_enabled(enabled: i32) {
    store::set_global_dedup_enabled(enabled != 0);
}

/// 动态配置剪贴板回收站策略（保留天数 0..=30，0=关闭回收站；最大条数默认 100；支持在 `t3k_clip_init` 前后任意时机调用）。
#[unsafe(no_mangle)]
pub extern "C" fn t3k_clip_set_trash_policy(retention_days: u32, max_items: u32) {
    store::set_global_trash_policy(retention_days, max_items as usize);
}
