#pragma once
// ─────────────────────────────────────────────────────────────────────────────
// ClipboardRustFfi.h — tools3000_clipboard_rs.lib 纯 Rust 持久化内核 C ABI 声明
// ─────────────────────────────────────────────────────────────────────────────

#ifndef TOOLS3000_CLIPBOARD_CLIPBOARDRUSTFFI_H
#define TOOLS3000_CLIPBOARD_CLIPBOARDRUSTFFI_H

#include <cstdint>

extern "C" {

int32_t t3k_clip_init(const char* data_dir_utf8);
void t3k_clip_shutdown();

uint64_t t3k_clip_add_item(
    uint8_t kind,
    const char* text_utf8,
    const char* image_file_utf8,
    uint32_t image_width,
    uint32_t image_height,
    const char* content_hash_utf8,
    const char* source_app_utf8,
    uint64_t byte_size,
    uint32_t max_items,
    uint32_t max_days,
    const char* html_file_utf8,
    const char* rtf_file_utf8);

uint64_t t3k_clip_add_item_with_group(
    uint8_t kind,
    const char* text_utf8,
    const char* image_file_utf8,
    uint32_t image_width,
    uint32_t image_height,
    const char* content_hash_utf8,
    const char* source_app_utf8,
    uint64_t byte_size,
    uint32_t max_items,
    uint32_t max_days,
    const char* html_file_utf8,
    const char* rtf_file_utf8,
    const char* source_group_key_utf8,
    int32_t replace_same_group);

char* t3k_clip_collect_image_files_for_delete_json(
    const uint64_t* ids,
    uint32_t count,
    int32_t skip_pinned,
    int32_t from_trash);

char* t3k_clip_collect_image_files_for_clear_json(int32_t keep_pinned);

char* t3k_clip_query_json(
    const char* query_utf8,
    const char* filter_kind_utf8,
    const char* group_id_utf8,
    uint32_t limit,
    uint32_t offset);

char* t3k_clip_get_item_json(uint64_t id);
int32_t t3k_clip_toggle_pin(uint64_t id);
int32_t t3k_clip_move_pinned_item(
    uint64_t id,
    int32_t action,
    const uint64_t* visible_pinned_ids,
    uint32_t visible_count);
int32_t t3k_clip_reorder_pinned_item(
    uint64_t drag_id,
    uint64_t target_id,
    int32_t insert_after);
int32_t t3k_clip_delete_item(uint64_t id);
uint32_t t3k_clip_delete_items_batch(const uint64_t* ids, uint32_t count, int32_t skip_pinned);
int32_t t3k_clip_update_item_text(uint64_t id, const char* new_text_utf8);
int32_t t3k_clip_set_item_note(uint64_t id, const char* note_utf8);
uint32_t t3k_clip_set_note_by_hash(const char* content_hash_utf8, const char* note_utf8);

char* t3k_clip_list_groups_json();
char* t3k_clip_create_group(const char* name_utf8);
int32_t t3k_clip_rename_group(const char* group_id_utf8, const char* new_name_utf8);
int32_t t3k_clip_delete_group(const char* group_id_utf8);
uint32_t t3k_clip_set_items_group(const uint64_t* ids, uint32_t count, const char* group_id_utf8);

uint32_t t3k_clip_clear_history(int32_t keep_pinned);
uint32_t t3k_clip_prune(uint32_t max_items, uint32_t max_days);
char* t3k_clip_stats_json();
void t3k_clip_free_string(char* ptr);

void t3k_clip_set_trash_policy(uint32_t retention_days, uint32_t max_items);
char* t3k_clip_delete_items_batch_with_ids_json(const uint64_t* ids, uint32_t count, int32_t skip_pinned);
char* t3k_clip_clear_history_with_ids_json(int32_t keep_pinned);
char* t3k_clip_query_trash_json(const char* query_utf8, uint32_t limit, uint32_t offset);
uint32_t t3k_clip_restore_trash_items(const uint64_t* ids, uint32_t count);
uint32_t t3k_clip_restore_all_trash();
uint32_t t3k_clip_purge_trash_items(const uint64_t* ids, uint32_t count);
uint32_t t3k_clip_empty_trash();

char* t3k_clipboard_export_filtered_json(
    int32_t include_text,
    int32_t include_color,
    int32_t include_image,
    int32_t include_file,
    uint64_t max_image_bytes,
    uint64_t max_total_image_bytes,
    uint32_t max_items);

int32_t t3k_clipboard_import_filtered_json(
    const char* payload_json_utf8,
    int32_t include_text,
    int32_t include_color,
    int32_t include_image,
    int32_t include_file,
    char** out_error_utf8);

void t3k_clipboard_free_string(char* ptr);

}  // extern "C"

#endif  // TOOLS3000_CLIPBOARD_CLIPBOARDRUSTFFI_H
