// ─────────────────────────────────────────────────────────────────────────────
// ffi.rs — Tools3000_ClipboardUi.dll C ABI 边界（100% catch_unwind 防崩溃隔离）
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::HashMap;
use std::ffi::{c_char, c_void, CStr, CString};
use std::panic::{catch_unwind, AssertUnwindSafe};
use std::path::PathBuf;

use crate::protocol::{
    AppMetaDto, AppearancePayload, ClipboardItemDto, GroupsSnapshotDto, NavKeyPayload,
    QuerySnapshotDto, QueueStateDto, SettingsPayload, ShowPayload, TrashSnapshotDto,
    UndoToastPayload, WindowStatePayload,
};
use crate::ui_runtime::{self, ActionCallbackFn, NativeDragExecFn};

fn cstr_to_str<'a>(ptr: *const c_char) -> &'a str {
    if ptr.is_null() {
        return "";
    }
    unsafe { CStr::from_ptr(ptr) }.to_str().unwrap_or("")
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_init(
    app_dir_utf8: *const c_char,
    blobs_dir_utf8: *const c_char,
    cb: Option<ActionCallbackFn>,
    user_data: *mut c_void,
) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let Some(func) = cb else { return 0 };
        let app_dir = PathBuf::from(cstr_to_str(app_dir_utf8));
        let blobs_dir = PathBuf::from(cstr_to_str(blobs_dir_utf8));
        if ui_runtime::init_runtime(app_dir, blobs_dir, func, user_data as usize) {
            1
        } else {
            0
        }
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_set_native_drag_handler(
    handler: Option<NativeDragExecFn>,
    user_data: *mut c_void,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        ui_runtime::set_native_drag_handler(handler, user_data as usize);
    }));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_set_pin_drag_handler(
    handler: Option<crate::pin_drag_out::PinDragExecFn>,
    user_data: *mut c_void,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        crate::pin_drag_out::set_pin_drag_handler(handler, user_data as usize);
    }));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_shutdown() {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        ui_runtime::shutdown_runtime();
    }));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_show(show_json_utf8: *const c_char) -> i32 {
    catch_unwind(AssertUnwindSafe(|| {
        let raw = cstr_to_str(show_json_utf8);
        let payload: ShowPayload = serde_json::from_str(raw).unwrap_or_default();
        if ui_runtime::show_window(payload) { 1 } else { 0 }
    }))
    .unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_hide() {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        ui_runtime::hide_window();
    }));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_trim_caches() {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        ui_runtime::trim_caches();
    }));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_trim_caches_tiered(clear_preview: i32, keep_hot_thumbs: i32) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let keep_opt = if keep_hot_thumbs < 0 {
            None
        } else {
            Some(keep_hot_thumbs as usize)
        };
        ui_runtime::trim_caches_tiered(clear_preview != 0, keep_opt);
    }));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_configure_cache_budget(max_thumbs: u32) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        ui_runtime::configure_cache_budget(max_thumbs as usize);
    }));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_set_loading(loading: i32) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        ui_runtime::set_loading(loading != 0);
    }));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_purge_window() {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        ui_runtime::purge_window();
    }));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_get_hwnd() -> isize {
    catch_unwind(AssertUnwindSafe(ui_runtime::get_hwnd)).unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_is_visible() -> i32 {
    catch_unwind(AssertUnwindSafe(|| if ui_runtime::is_visible() { 1 } else { 0 })).unwrap_or(0)
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_set_appearance(appearance_json_utf8: *const c_char) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let raw = cstr_to_str(appearance_json_utf8);
        if let Ok(payload) = serde_json::from_str::<AppearancePayload>(raw) {
            ui_runtime::set_appearance(payload);
        }
    }));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_set_items_snapshot(items_json_utf8: *const c_char, request_seq: u64) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let raw = cstr_to_str(items_json_utf8);
        if let Ok(snapshot) = serde_json::from_str::<QuerySnapshotDto>(raw) {
            ui_runtime::set_items_snapshot(snapshot, request_seq);
        }
    }));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_set_trash_snapshot(trash_json_utf8: *const c_char, request_seq: u64) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let raw = cstr_to_str(trash_json_utf8);
        if let Ok(snapshot) = serde_json::from_str::<TrashSnapshotDto>(raw) {
            crate::trash_ops::set_trash_snapshot(snapshot, request_seq);
        }
    }));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_upsert_app_meta(app_meta_json_utf8: *const c_char) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let raw = cstr_to_str(app_meta_json_utf8);
        if let Ok(map) = serde_json::from_str::<HashMap<String, AppMetaDto>>(raw) {
            ui_runtime::upsert_app_meta(map);
        }
    }));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_set_groups(groups_json_utf8: *const c_char) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let raw = cstr_to_str(groups_json_utf8);
        if let Ok(snapshot) = serde_json::from_str::<GroupsSnapshotDto>(raw) {
            ui_runtime::set_groups(snapshot);
        }
    }));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_set_item_detail(item_id: u64, detail_json_utf8: *const c_char) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let raw = cstr_to_str(detail_json_utf8);
        if let Ok(item) = serde_json::from_str::<ClipboardItemDto>(raw) {
            ui_runtime::set_item_detail(item_id, item);
        }
    }));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_set_queue_state(queue_json_utf8: *const c_char) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let raw = cstr_to_str(queue_json_utf8);
        if let Ok(queue) = serde_json::from_str::<QueueStateDto>(raw) {
            ui_runtime::set_queue_state(queue);
        }
    }));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_set_settings(settings_json_utf8: *const c_char) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let raw = cstr_to_str(settings_json_utf8);
        if let Ok(settings) = serde_json::from_str::<SettingsPayload>(raw) {
            ui_runtime::set_settings(settings);
        }
    }));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_set_window_state(window_state_json_utf8: *const c_char) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let raw = cstr_to_str(window_state_json_utf8);
        if let Ok(ws) = serde_json::from_str::<WindowStatePayload>(raw) {
            ui_runtime::set_window_state(ws);
        }
    }));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_apply_bounds(
    left: i32,
    top: i32,
    right: i32,
    bottom: i32,
    maximized: i32,
) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        ui_runtime::apply_bounds(left, top, right, bottom, maximized != 0);
    }));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_focus_search() {
    let _ = catch_unwind(AssertUnwindSafe(ui_runtime::focus_search));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_set_no_activate(no_activate: i32) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        ui_runtime::set_no_activate(no_activate != 0);
    }));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_set_topmost(topmost: i32) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        ui_runtime::set_topmost(topmost != 0);
    }));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_dispatch_nav_key(nav_json_utf8: *const c_char) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let raw = cstr_to_str(nav_json_utf8);
        if let Ok(nav) = serde_json::from_str::<NavKeyPayload>(raw) {
            ui_runtime::dispatch_nav_key(nav);
        }
    }));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_notify_drag_ended() {
    let _ = catch_unwind(AssertUnwindSafe(ui_runtime::notify_drag_ended));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_show_toast(message_utf8: *const c_char) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let msg = cstr_to_str(message_utf8).to_string();
        if !msg.is_empty() {
            ui_runtime::show_toast(msg);
        }
    }));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_show_undo_toast(payload_json_utf8: *const c_char) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        let raw = cstr_to_str(payload_json_utf8);
        if let Ok(payload) = serde_json::from_str::<UndoToastPayload>(raw) {
            if !payload.ids.is_empty() {
                crate::trash_ops::show_undo_toast_from_host(payload);
            }
        }
    }));
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_get_diagnostics_json() -> *mut c_char {
    catch_unwind(AssertUnwindSafe(|| {
        let json_str = ui_runtime::diagnostics_json();
        CString::new(json_str)
            .map(CString::into_raw)
            .unwrap_or(std::ptr::null_mut())
    }))
    .unwrap_or(std::ptr::null_mut())
}

#[no_mangle]
pub extern "C" fn t3k_clip_ui_free_string(ptr: *mut c_char) {
    let _ = catch_unwind(AssertUnwindSafe(|| {
        if !ptr.is_null() {
            unsafe {
                let _ = CString::from_raw(ptr);
            }
        }
    }));
}
