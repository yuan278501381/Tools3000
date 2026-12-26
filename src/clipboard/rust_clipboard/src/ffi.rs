// ─────────────────────────────────────────────────────────────────────────────
// ffi.rs — C ABI 零开销导出层（供 C++ ClipboardManager 线程安全调用）
// ─────────────────────────────────────────────────────────────────────────────

use crate::store::ClipboardStore;
use std::ffi::{CStr, CString};
use std::os::raw::c_char;
use std::path::PathBuf;
use std::ptr;
use std::slice;
use std::sync::{Mutex, OnceLock};

static GLOBAL_STORE: OnceLock<Mutex<Option<ClipboardStore>>> = OnceLock::new();

fn store_slot() -> &'static Mutex<Option<ClipboardStore>> {
    GLOBAL_STORE.get_or_init(|| Mutex::new(None))
}

unsafe fn cstr_to_str<'a>(ptr: *const c_char) -> &'a str { unsafe {
    if ptr.is_null() {
        return "";
    }
    CStr::from_ptr(ptr).to_str().unwrap_or("")
}}

fn string_to_c_ptr(s: String) -> *mut c_char {
    match CString::new(s) {
        Ok(cs) => cs.into_raw(),
        Err(_) => CString::new("{}")
            .map(|c| c.into_raw())
            .unwrap_or(ptr::null_mut()),
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_clip_init(data_dir_utf8: *const c_char) -> i32 { unsafe {
    let dir_str = cstr_to_str(data_dir_utf8);
    if dir_str.is_empty() {
        return 0;
    }
    if let Ok(mut guard) = store_slot().lock() {
        *guard = Some(ClipboardStore::open(PathBuf::from(dir_str)));
        return 1;
    }
    0
}}

#[unsafe(no_mangle)]
pub extern "C" fn t3k_clip_shutdown() {
    if let Ok(mut guard) = store_slot().lock() {
        if let Some(store) = guard.as_mut() {
            store.flush_durable();
        }
        *guard = None;
    }
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_clip_add_item(
    kind: u8,
    text_utf8: *const c_char,
    image_file_utf8: *const c_char,
    image_width: u32,
    image_height: u32,
    content_hash_utf8: *const c_char,
    source_app_utf8: *const c_char,
    byte_size: u64,
    max_items: u32,
    max_days: u32,
    html_file_utf8: *const c_char,
    rtf_file_utf8: *const c_char,
) -> u64 { unsafe {
    let text = cstr_to_str(text_utf8);
    let image_file = cstr_to_str(image_file_utf8);
    let hash = cstr_to_str(content_hash_utf8);
    let app = cstr_to_str(source_app_utf8);
    let html_file = cstr_to_str(html_file_utf8);
    let rtf_file = cstr_to_str(rtf_file_utf8);

    if let Ok(mut guard) = store_slot().lock() {
        if let Some(store) = guard.as_mut() {
            return store.add_item(
                kind,
                text,
                image_file,
                image_width,
                image_height,
                hash,
                app,
                byte_size,
                max_items,
                max_days,
                html_file,
                rtf_file,
            );
        }
    }
    0
}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_clip_add_item_with_group(
    kind: u8,
    text_utf8: *const c_char,
    image_file_utf8: *const c_char,
    image_width: u32,
    image_height: u32,
    content_hash_utf8: *const c_char,
    source_app_utf8: *const c_char,
    byte_size: u64,
    max_items: u32,
    max_days: u32,
    html_file_utf8: *const c_char,
    rtf_file_utf8: *const c_char,
    source_group_key_utf8: *const c_char,
    replace_same_group: i32,
) -> u64 { unsafe {
    let text = cstr_to_str(text_utf8);
    let image_file = cstr_to_str(image_file_utf8);
    let hash = cstr_to_str(content_hash_utf8);
    let app = cstr_to_str(source_app_utf8);
    let html_file = cstr_to_str(html_file_utf8);
    let rtf_file = cstr_to_str(rtf_file_utf8);
    let group_key = cstr_to_str(source_group_key_utf8);

    if let Ok(mut guard) = store_slot().lock() {
        if let Some(store) = guard.as_mut() {
            return store.add_item_with_group(
                kind,
                text,
                image_file,
                image_width,
                image_height,
                hash,
                app,
                byte_size,
                max_items,
                max_days,
                html_file,
                rtf_file,
                group_key,
                replace_same_group != 0,
            );
        }
    }
    0
}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_clip_collect_image_files_for_delete_json(
    ids: *const u64,
    count: u32,
    skip_pinned: i32,
    from_trash: i32,
) -> *mut c_char { unsafe {
    let slice_ids: &[u64] = if ids.is_null() || count == 0 {
        &[]
    } else {
        slice::from_raw_parts(ids, count as usize)
    };
    if let Ok(guard) = store_slot().lock() {
        if let Some(store) = guard.as_ref() {
            return string_to_c_ptr(store.collect_image_files_for_delete_json(
                slice_ids,
                skip_pinned != 0,
                from_trash != 0,
            ));
        }
    }
    string_to_c_ptr("[]".to_string())
}}

#[unsafe(no_mangle)]
pub extern "C" fn t3k_clip_collect_image_files_for_clear_json(keep_pinned: i32) -> *mut c_char {
    if let Ok(guard) = store_slot().lock() {
        if let Some(store) = guard.as_ref() {
            return string_to_c_ptr(store.collect_image_files_for_clear_json(keep_pinned != 0));
        }
    }
    string_to_c_ptr("[]".to_string())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_clip_query_json(
    query_utf8: *const c_char,
    filter_kind_utf8: *const c_char,
    group_id_utf8: *const c_char,
    limit: u32,
    offset: u32,
) -> *mut c_char { unsafe {
    t3k_clip_query_json_v2(query_utf8, filter_kind_utf8, group_id_utf8, limit, offset, 0)
}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_clip_query_json_v2(
    query_utf8: *const c_char,
    filter_kind_utf8: *const c_char,
    group_id_utf8: *const c_char,
    limit: u32,
    offset: u32,
    exclude_pinned: i32,
) -> *mut c_char { unsafe {
    let query = cstr_to_str(query_utf8);
    let filter_kind = cstr_to_str(filter_kind_utf8);
    let group_id = cstr_to_str(group_id_utf8);
    if let Ok(guard) = store_slot().lock() {
        if let Some(store) = guard.as_ref() {
            return string_to_c_ptr(store.query_json_with_options(
                query,
                filter_kind,
                group_id,
                limit as usize,
                offset as usize,
                exclude_pinned != 0,
            ));
        }
    }
    string_to_c_ptr(
        "{\"total\":0,\"matched\":0,\"pinnedCount\":0,\"hiddenPinnedCount\":0,\"trashCount\":0,\"items\":[]}"
            .to_string(),
    )
}}

#[unsafe(no_mangle)]
pub extern "C" fn t3k_clip_get_item_json(id: u64) -> *mut c_char {
    if let Ok(guard) = store_slot().lock() {
        if let Some(store) = guard.as_ref() {
            if let Some(json) = store.get_item_json(id) {
                return string_to_c_ptr(json);
            }
        }
    }
    ptr::null_mut()
}

#[unsafe(no_mangle)]
pub extern "C" fn t3k_clip_toggle_pin(id: u64) -> i32 {
    if let Ok(mut guard) = store_slot().lock() {
        if let Some(store) = guard.as_mut() {
            return match store.toggle_pin(id) {
                Some(true) => 1,
                Some(false) => 0,
                None => -1,
            };
        }
    }
    -1
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_clip_move_pinned_item(
    id: u64,
    action: i32,
    visible_pinned_ids: *const u64,
    visible_count: u32,
) -> i32 { unsafe {
    let visible: &[u64] = if visible_pinned_ids.is_null() || visible_count == 0 {
        &[]
    } else {
        slice::from_raw_parts(visible_pinned_ids, visible_count as usize)
    };
    if let Ok(mut guard) = store_slot().lock() {
        if let Some(store) = guard.as_mut() {
            return if store.move_pinned_item(id, action, visible) {
                1
            } else {
                0
            };
        }
    }
    0
}}

#[unsafe(no_mangle)]
pub extern "C" fn t3k_clip_reorder_pinned_item(
    drag_id: u64,
    target_id: u64,
    insert_after: i32,
) -> i32 {
    if let Ok(mut guard) = store_slot().lock() {
        if let Some(store) = guard.as_mut() {
            return if store.reorder_pinned_item(drag_id, target_id, insert_after != 0) {
                1
            } else {
                0
            };
        }
    }
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn t3k_clip_delete_item(id: u64) -> i32 {
    if let Ok(mut guard) = store_slot().lock() {
        if let Some(store) = guard.as_mut() {
            return if store.delete_item(id) { 1 } else { 0 };
        }
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_clip_delete_items_batch(
    ids: *const u64,
    count: u32,
    skip_pinned: i32,
) -> u32 { unsafe {
    if ids.is_null() || count == 0 {
        return 0;
    }
    let slice_ids = slice::from_raw_parts(ids, count as usize);
    if let Ok(mut guard) = store_slot().lock() {
        if let Some(store) = guard.as_mut() {
            return store.delete_items_batch(slice_ids, skip_pinned != 0);
        }
    }
    0
}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_clip_update_item_text(id: u64, new_text_utf8: *const c_char) -> i32 { unsafe {
    let text = cstr_to_str(new_text_utf8);
    if let Ok(mut guard) = store_slot().lock() {
        if let Some(store) = guard.as_mut() {
            return if store.update_item_text(id, text) { 1 } else { 0 };
        }
    }
    0
}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_clip_set_item_note(id: u64, note_utf8: *const c_char) -> i32 { unsafe {
    let note = cstr_to_str(note_utf8);
    if let Ok(mut guard) = store_slot().lock() {
        if let Some(store) = guard.as_mut() {
            return if store.set_item_note(id, note) { 1 } else { 0 };
        }
    }
    0
}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_clip_set_note_by_hash(
    content_hash_utf8: *const c_char,
    note_utf8: *const c_char,
) -> u32 { unsafe {
    let hash = cstr_to_str(content_hash_utf8);
    let note = cstr_to_str(note_utf8);
    if let Ok(mut guard) = store_slot().lock() {
        if let Some(store) = guard.as_mut() {
            return store.set_note_by_content_hash(hash, note);
        }
    }
    0
}}

#[unsafe(no_mangle)]
pub extern "C" fn t3k_clip_list_groups_json() -> *mut c_char {
    if let Ok(guard) = store_slot().lock() {
        if let Some(store) = guard.as_ref() {
            return string_to_c_ptr(store.list_groups_json());
        }
    }
    string_to_c_ptr("{\"groups\":[]}".to_string())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_clip_create_group(name_utf8: *const c_char) -> *mut c_char { unsafe {
    let name = cstr_to_str(name_utf8);
    if let Ok(mut guard) = store_slot().lock() {
        if let Some(store) = guard.as_mut() {
            if let Some(json) = store.create_group(name) {
                return string_to_c_ptr(json);
            }
        }
    }
    ptr::null_mut()
}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_clip_rename_group(
    group_id_utf8: *const c_char,
    new_name_utf8: *const c_char,
) -> i32 { unsafe {
    let gid = cstr_to_str(group_id_utf8);
    let new_name = cstr_to_str(new_name_utf8);
    if let Ok(mut guard) = store_slot().lock() {
        if let Some(store) = guard.as_mut() {
            return if store.rename_group(gid, new_name) { 1 } else { 0 };
        }
    }
    0
}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_clip_delete_group(group_id_utf8: *const c_char) -> i32 { unsafe {
    let gid = cstr_to_str(group_id_utf8);
    if let Ok(mut guard) = store_slot().lock() {
        if let Some(store) = guard.as_mut() {
            return if store.delete_group(gid) { 1 } else { 0 };
        }
    }
    0
}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_clip_set_items_group(
    ids: *const u64,
    count: u32,
    group_id_utf8: *const c_char,
) -> u32 { unsafe {
    if ids.is_null() || count == 0 {
        return 0;
    }
    let slice_ids = slice::from_raw_parts(ids, count as usize);
    let gid = cstr_to_str(group_id_utf8);
    if let Ok(mut guard) = store_slot().lock() {
        if let Some(store) = guard.as_mut() {
            return store.set_items_group(slice_ids, gid);
        }
    }
    0
}}

#[unsafe(no_mangle)]
pub extern "C" fn t3k_clip_clear_history(keep_pinned: i32) -> u32 {
    if let Ok(mut guard) = store_slot().lock() {
        if let Some(store) = guard.as_mut() {
            return store.clear_history(keep_pinned != 0);
        }
    }
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn t3k_clip_prune(max_items: u32, max_days: u32) -> u32 {
    if let Ok(mut guard) = store_slot().lock() {
        if let Some(store) = guard.as_mut() {
            return store.prune(max_items, max_days);
        }
    }
    0
}

#[unsafe(no_mangle)]
pub extern "C" fn t3k_clip_stats_json() -> *mut c_char {
    if let Ok(guard) = store_slot().lock() {
        if let Some(store) = guard.as_ref() {
            return string_to_c_ptr(store.stats_json());
        }
    }
    string_to_c_ptr("{\"totalCount\":0,\"pinnedCount\":0,\"trashCount\":0,\"trashRetentionDays\":7,\"groupCount\":0,\"textCount\":0,\"imageCount\":0,\"filesCount\":0,\"colorCount\":0,\"contentBytes\":0,\"diskBytes\":0,\"dataDir\":\"\"}".to_string())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_clip_delete_items_batch_with_ids_json(
    ids: *const u64,
    count: u32,
    skip_pinned: i32,
) -> *mut c_char { unsafe {
    if ids.is_null() || count == 0 {
        return string_to_c_ptr("{\"removed\":0,\"trashedIds\":[]}".to_string());
    }
    let slice_ids = slice::from_raw_parts(ids, count as usize);
    if let Ok(mut guard) = store_slot().lock() {
        if let Some(store) = guard.as_mut() {
            return string_to_c_ptr(
                store.delete_items_batch_with_ids_json(slice_ids, skip_pinned != 0),
            );
        }
    }
    string_to_c_ptr("{\"removed\":0,\"trashedIds\":[]}".to_string())
}}

#[unsafe(no_mangle)]
pub extern "C" fn t3k_clip_clear_history_with_ids_json(keep_pinned: i32) -> *mut c_char {
    if let Ok(mut guard) = store_slot().lock() {
        if let Some(store) = guard.as_mut() {
            return string_to_c_ptr(store.clear_history_with_ids_json(keep_pinned != 0));
        }
    }
    string_to_c_ptr("{\"removed\":0,\"trashedIds\":[]}".to_string())
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_clip_query_trash_json(
    query_utf8: *const c_char,
    limit: u32,
    offset: u32,
) -> *mut c_char { unsafe {
    let query = cstr_to_str(query_utf8);
    if let Ok(mut guard) = store_slot().lock() {
        if let Some(store) = guard.as_mut() {
            return string_to_c_ptr(store.query_trash_json(query, offset as usize, limit as usize));
        }
    }
    let (days, max_items) = crate::trash::global_trash_policy();
    string_to_c_ptr(crate::trash::empty_trash_query_json(days, max_items))
}}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_clip_restore_trash_items(ids: *const u64, count: u32) -> u32 { unsafe {
    if ids.is_null() || count == 0 {
        return 0;
    }
    let slice_ids = slice::from_raw_parts(ids, count as usize);
    if let Ok(mut guard) = store_slot().lock() {
        if let Some(store) = guard.as_mut() {
            return store.restore_trash_items(slice_ids);
        }
    }
    0
}}

#[unsafe(no_mangle)]
pub extern "C" fn t3k_clip_restore_all_trash() -> u32 {
    if let Ok(mut guard) = store_slot().lock() {
        if let Some(store) = guard.as_mut() {
            return store.restore_all_trash();
        }
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_clip_purge_trash_items(ids: *const u64, count: u32) -> u32 { unsafe {
    if ids.is_null() || count == 0 {
        return 0;
    }
    let slice_ids = slice::from_raw_parts(ids, count as usize);
    if let Ok(mut guard) = store_slot().lock() {
        if let Some(store) = guard.as_mut() {
            return store.purge_trash_items(slice_ids);
        }
    }
    0
}}

#[unsafe(no_mangle)]
pub extern "C" fn t3k_clip_empty_trash() -> u32 {
    if let Ok(mut guard) = store_slot().lock() {
        if let Some(store) = guard.as_mut() {
            return store.empty_trash();
        }
    }
    0
}

#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_clip_free_string(ptr: *mut c_char) { unsafe {
    if !ptr.is_null() {
        drop(CString::from_raw(ptr));
    }
}}

/// 统一语义别名：释放由 t3k_clipboard_* / t3k_clip_* 返回的堆字符串（零泄漏）
#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_clipboard_free_string(ptr: *mut c_char) { unsafe {
    t3k_clip_free_string(ptr);
}}

/// 按类型与体积护栏导出剪贴板快照 JSON（调用方须使用 t3k_clipboard_free_string 释放返回值）
#[unsafe(no_mangle)]
pub extern "C" fn t3k_clipboard_export_filtered_json(
    include_text: i32,
    include_color: i32,
    include_image: i32,
    include_file: i32,
    max_image_bytes: u64,
    max_total_image_bytes: u64,
    max_items: u32,
) -> *mut c_char {
    if let Ok(guard) = store_slot().lock() {
        if let Some(store) = guard.as_ref() {
            let max_img = max_image_bytes.min(usize::MAX as u64) as usize;
            let max_total = max_total_image_bytes.min(usize::MAX as u64) as usize;
            return string_to_c_ptr(store.export_filtered_json(
                include_text != 0,
                include_color != 0,
                include_image != 0,
                include_file != 0,
                max_img,
                max_total,
                max_items as usize,
            ));
        }
    }
    ptr::null_mut()
}

/// 按类型过滤并幂等去重合并导入剪贴板快照 JSON。
/// 返回值 >= 0 表示成功新增导入的条目数；返回 < 0 表示失败（若 out_error_utf8 非空则写入错误信息，须以 t3k_clipboard_free_string 释放）。
#[unsafe(no_mangle)]
pub unsafe extern "C" fn t3k_clipboard_import_filtered_json(
    payload_json_utf8: *const c_char,
    include_text: i32,
    include_color: i32,
    include_image: i32,
    include_file: i32,
    out_error_utf8: *mut *mut c_char,
) -> i32 { unsafe {
    if !out_error_utf8.is_null() {
        *out_error_utf8 = ptr::null_mut();
    }
    let payload = cstr_to_str(payload_json_utf8);
    if payload.trim().is_empty() {
        if !out_error_utf8.is_null() {
            *out_error_utf8 = string_to_c_ptr("empty_clipboard_payload".to_string());
        }
        return -1;
    }
    if let Ok(mut guard) = store_slot().lock() {
        if let Some(store) = guard.as_mut() {
            match store.import_filtered_json(
                payload,
                include_text != 0,
                include_color != 0,
                include_image != 0,
                include_file != 0,
            ) {
                Ok(count) => return count.min(i32::MAX as usize) as i32,
                Err(err) => {
                    if !out_error_utf8.is_null() {
                        *out_error_utf8 = string_to_c_ptr(err);
                    }
                    return -1;
                }
            }
        }
    }
    if !out_error_utf8.is_null() {
        *out_error_utf8 = string_to_c_ptr("clipboard_store_not_initialized".to_string());
    }
    -1
}}
