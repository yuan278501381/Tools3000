//! P2 (`Tools3000_GpuiHost.exe`) 剪贴板面板全量 38 条上行事件路由与防回退单测 (`inbound_events.rs`)。

use std::sync::Arc;
use std::sync::atomic::Ordering;

use serde_json::{Value, json};
use t3k_clipboard::{normalize_density_category, normalize_list_density};
use t3k_ipc::{HostEnvelope, OutboundPriority};
use t3k_logging::t3k_info;

use super::*;

/// 与 GPUI `native_drag.rs` 1:1 对齐的原生拖拽结束状态码单一事实源。
const NATIVE_DRAG_STATUS_CANCELLED: i64 = 1;
const NATIVE_DRAG_STATUS_DROPPED_BY_OLE: i64 = 2;
const NATIVE_DRAG_STATUS_NEED_SMART_PASTE: i64 = 3;

/// 纯函数：解析 `nativeDragFinished` 状态码与 `needSmartPaste` 契约，返回 `(delivered, need_smart_paste)`。
pub(crate) fn classify_native_drag_finished(payload: &Value) -> (bool, bool) {
    let status = payload.get("status").and_then(Value::as_i64).unwrap_or(0);
    if status == NATIVE_DRAG_STATUS_CANCELLED {
        return (false, false);
    }
    let need_smart_paste = payload
        .get("needSmartPaste")
        .and_then(Value::as_bool)
        .unwrap_or(status == NATIVE_DRAG_STATUS_NEED_SMART_PASTE);
    let delivered = status == NATIVE_DRAG_STATUS_DROPPED_BY_OLE || need_smart_paste;
    (delivered, need_smart_paste)
}

/// 承接 P2 `Tools3000_GpuiHost.exe` 上行全部 `clipboard` / `superpanel` / `lifecycle` 事件。
pub(crate) fn handle_gpui_inbound_event(coord: &Arc<P1RuntimeCoordinator>, env: &HostEnvelope) {
    let target = env.target.as_str();
    let method = env.method.as_str();
    let p = &env.payload;

    if target == "lifecycle" && method == "idleExit" {
        if let Ok(mut g) = bridge_ui_state().lock() {
            g.visible = false;
            g.focused = false;
        }
        t3k_info!("收到 P2 GpuiHost 零窗口闲置自退通知 (idleExit)");
        return;
    }

    if target == "superpanel" {
        if method == "actionInvoked"
            && let Some(action_id) = p
                .get("actionId")
                .or_else(|| p.get("id"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
            && let Err(err) = execute_tray_or_panel_action(coord, action_id, p)
        {
            t3k_warn!("superpanel:actionInvoked({action_id}) 执行失败: {err}");
        }
        return;
    }

    if target != "clipboard" {
        return;
    }

    if overlay_nav::should_rearm_overlay_keyboard_nav_on_ui_action(method) {
        overlay_nav::set_keyboard_nav_armed(true);
    }

    match method {
        // ── 1. 查询 / 回收站 / 全文详情 ──
        "query" | "queryItems" => {
            let query = p.get("query").and_then(Value::as_str).unwrap_or("");
            let kind = p
                .get("category")
                .or_else(|| p.get("kind"))
                .and_then(Value::as_str)
                .unwrap_or("all");
            let group_id = p.get("groupId").and_then(Value::as_str).unwrap_or("");
            let limit = p
                .get("limit")
                .and_then(Value::as_u64)
                .map(|n| n as usize)
                .unwrap_or(CLIPBOARD_DEFAULT_QUERY_LIMIT);
            let offset = p
                .get("offset")
                .and_then(Value::as_u64)
                .map(|n| n as usize)
                .unwrap_or(0);
            let seq = p.get("requestSeq").and_then(Value::as_u64).unwrap_or(0);
            let explicit_excl = p.get("excludePinned").and_then(Value::as_bool);
            if let Ok(mut g) = bridge_ui_state().lock() {
                g.trash_mode = false;
                g.last_query = query.to_string();
                g.last_kind = kind.to_string();
                g.last_group_id = group_id.to_string();
                g.last_limit = limit;
            }
            push_items_snapshot(coord, query, kind, group_id, limit, offset, explicit_excl, seq);
        }
        "queryPage" => {
            let query = p.get("query").and_then(Value::as_str).unwrap_or("");
            let kind = p
                .get("category")
                .or_else(|| p.get("kind"))
                .and_then(Value::as_str)
                .unwrap_or("all");
            let group_id = p.get("groupId").and_then(Value::as_str).unwrap_or("");
            let limit = p
                .get("limit")
                .and_then(Value::as_u64)
                .map(|n| n as usize)
                .unwrap_or(CLIPBOARD_DEFAULT_QUERY_LIMIT);
            let offset = p
                .get("offset")
                .and_then(Value::as_u64)
                .map(|n| n as usize)
                .unwrap_or(0);
            let seq = p.get("requestSeq").and_then(Value::as_u64).unwrap_or(0);
            let explicit_excl = p.get("excludePinned").and_then(Value::as_bool);
            push_items_page(coord, query, kind, group_id, limit, offset, explicit_excl, seq);
        }
        "queryTrash" => {
            let query = p.get("query").and_then(Value::as_str).unwrap_or("");
            let limit = p
                .get("limit")
                .and_then(Value::as_u64)
                .map(|n| n as usize)
                .unwrap_or(CLIPBOARD_DEFAULT_QUERY_LIMIT);
            let offset = p
                .get("offset")
                .and_then(Value::as_u64)
                .map(|n| n as usize)
                .unwrap_or(0);
            let seq = p.get("requestSeq").and_then(Value::as_u64).unwrap_or(0);
            if let Ok(mut g) = bridge_ui_state().lock() {
                g.trash_mode = true;
                g.last_query = query.to_string();
                g.last_limit = limit;
            }
            let snap = coord.clipboard_mgr().query_trash_json(query, offset, limit);
            send_clipboard_cmd(
                coord,
                "setTrashSnapshot",
                json!({ "requestSeq": seq, "snapshot": snap }),
            );
        }
        "exitTrashMode" => {
            let seq = p.get("requestSeq").and_then(Value::as_u64).unwrap_or(0);
            if let Ok(mut g) = bridge_ui_state().lock() {
                g.trash_mode = false;
            }
            refresh_current_clipboard_view(coord, seq);
        }
        "getDragPayload" => {
            let id = p.get("id").and_then(Value::as_u64).unwrap_or(0);
            let item = coord
                .clipboard_mgr()
                .get_item_json(id)
                .unwrap_or(serde_json::Value::Null);
            if env.id != 0 {
                let _ = coord.registry().send_resident_envelope(
                    ResidentRole::GpuiHost,
                    &HostEnvelope {
                        kind: "rpc_resp".to_string(),
                        id: env.id,
                        target: env.target.clone(),
                        method: env.method.clone(),
                        payload: json!({ "id": id, "item": item }),
                        trace_id: env.trace_id.clone(),
                    },
                    OutboundPriority::ControlHigh,
                );
            }
        }
        "getItem" | "getItemDetail" => {
            let id = p.get("id").and_then(Value::as_u64).unwrap_or(0);
            if let Some(mut item) = coord.clipboard_mgr().get_item_json(id) {
                if item.get("kind").and_then(Value::as_str) == Some("image")
                    && let Some(obj) = item.as_object_mut()
                {
                    let has_sc = sidecar_exists_for_image(coord, &Value::Object(obj.clone()));
                    obj.insert("hasSidecar".to_string(), json!(has_sc));
                }
                send_clipboard_cmd(coord, "setItemDetail", json!({ "id": id, "item": item }));
            }
        }
        "setActivePreviewTarget" => {
            let img_id = p.get("imageItemId").and_then(Value::as_u64).unwrap_or(0);
            if let Ok(mut g) = bridge_ui_state().lock() {
                g.active_preview_image_id = img_id;
            }
            if img_id != 0
                && let Some(item) = coord.clipboard_mgr().get_item_json(img_id)
            {
                let has_sc = sidecar_exists_for_image(coord, &item);
                send_clipboard_cmd(
                    coord,
                    "setItemDetail",
                    json!({ "id": img_id, "item": { "id": img_id, "hasSidecar": has_sc } }),
                );
            }
        }

        // ── 2. 粘贴 / 仅复制 / 批量合并粘贴 / 色值路径原文复制 ──
        "pasteItem" => handle_clipboard_paste_item(coord, p),
        "pasteItemsBatch" | "pasteItems" | "mergePaste" => handle_clipboard_paste_items(coord, p),
        "copyRawText" => {
            if let Some(text) = p.get("text").and_then(Value::as_str)
                && !text.is_empty()
            {
                let _ = write_text_and_rich_to_os_clipboard(coord.clipboard_mgr(), text, None, None);
            }
        }

        // ── 3. 置顶 / 置顶四元排序 / 屏幕贴图 / OCR / 翻译 / 再标注 ──
        "togglePin" => {
            if let Some(id) = p.get("id").and_then(Value::as_u64) {
                let _ = coord.clipboard_mgr().toggle_pin(id);
                refresh_current_clipboard_view(coord, 0);
            }
        }
        "movePinnedItem" => {
            let id = p.get("id").and_then(Value::as_u64).unwrap_or(0);
            let action = p
                .get("moveAction")
                .or_else(|| p.get("action"))
                .and_then(Value::as_i64)
                .unwrap_or(0) as i32;
            let visible_ids = p
                .get("visiblePinnedIds")
                .and_then(Value::as_array)
                .map(|arr| arr.iter().filter_map(Value::as_u64).collect::<Vec<_>>())
                .unwrap_or_default();
            if id != 0 && coord.clipboard_mgr().move_pinned_item(id, action, &visible_ids) {
                refresh_current_clipboard_view(coord, 0);
            }
        }
        "reorderPinnedItem" => {
            let drag_id = p.get("dragId").and_then(Value::as_u64).unwrap_or(0);
            let target_id = p.get("targetId").and_then(Value::as_u64).unwrap_or(0);
            let insert_after = p
                .get("insertAfter")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if drag_id != 0
                && target_id != 0
                && coord
                    .clipboard_mgr()
                    .reorder_pinned_item(drag_id, target_id, insert_after)
            {
                refresh_current_clipboard_view(coord, 0);
            }
        }
        "pinItem" | "pinScreen" => {
            if let Some(id) = p.get("id").and_then(Value::as_u64) {
                let auto_ocr = p.get("autoOcr").and_then(Value::as_bool).unwrap_or(false);
                let auto_tr = p
                    .get("autoTranslate")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                dispatch_pin_clipboard_item_to_overlay(coord, id, auto_ocr, auto_tr, None);
            }
        }
        "editImage" => {
            let capture_enabled = coord
                .config_store()
                .get_value("/plugins/capture/enabled")
                .and_then(|v| v.as_bool())
                .unwrap_or(true);
            if !capture_enabled {
                return;
            }
            if let Some(id) = p.get("id").and_then(Value::as_u64)
                && let Some(item) = coord.clipboard_mgr().get_item_json(id)
                && let Some(reedit_payload) = sidecar_probe::build_clipboard_reedit_payload(coord, id, &item)
            {
                hide_clipboard_window_and_mark(coord, "editImage");
                let _ = coord.registry().ensure_resident(
                    ResidentRole::OverlayHost,
                    Some(Arc::clone(coord.bridge())),
                    None,
                    false,
                    monotonic_ms(),
                );
                let _ = coord
                    .registry()
                    .grant_foreground_if_needed(ResidentRole::OverlayHost, false);
                let _ = coord.registry().send_resident_envelope(
                    ResidentRole::OverlayHost,
                    &HostEnvelope::cmd("capture", "editImageWithSidecar", reedit_payload),
                    OutboundPriority::ControlHigh,
                );
            }
        }
        "openImageViewer" => {
            if let Some(id) = p.get("id").and_then(Value::as_u64) {
                open_clipboard_image_item_async(coord, id);
            }
        }
        "saveImageAs" => {
            if let Some(id) = p.get("id").and_then(Value::as_u64) {
                save_image_item_as_async(coord, id);
            }
        }
        "openFolder" => {
            if let Some(path) = p.get("path").and_then(Value::as_str) {
                let _ = open_folder_and_select(path);
            }
        }

        // ── 4. 删除 / 清空 / 回收站恢复与彻底清理 / 5 秒撤销条 ──
        "deleteItem" => {
            if let Some(id) = p.get("id").and_then(Value::as_u64)
                && coord.clipboard_mgr().delete_item(id)
            {
                push_undo_toast_if_soft_deleted(coord, vec![id]);
                refresh_current_clipboard_view(coord, 0);
                push_groups_snapshot(coord);
            }
        }
        "deleteItems" => {
            let ids = parse_u64_ids(p);
            let skip_pinned = p.get("skipPinned").and_then(Value::as_bool).unwrap_or(false);
            if !ids.is_empty() {
                let undo_ids: Vec<u64> = if skip_pinned {
                    ids.iter()
                        .copied()
                        .filter(|&id| {
                            coord
                                .clipboard_mgr()
                                .get_item_json(id)
                                .is_some_and(|it| !it.get("pinned").and_then(Value::as_bool).unwrap_or(false))
                        })
                        .collect()
                } else {
                    ids.clone()
                };
                let removed = coord.clipboard_mgr().delete_items(&ids, skip_pinned);
                if removed > 0 {
                    push_undo_toast_if_soft_deleted(coord, undo_ids);
                }
                refresh_current_clipboard_view(coord, 0);
                push_groups_snapshot(coord);
            }
        }
        "clearHistory" => {
            let keep_pinned = p.get("keepPinned").and_then(Value::as_bool).unwrap_or(true);
            let snapshot_before = if coord.clipboard_mgr().get_settings().trash_retention_days > 0 {
                coord
                    .clipboard_mgr()
                    .query_items_json("", "all", "", CLIPBOARD_MAX_QUERY_LIMIT, 0, keep_pinned)
                    .get("items")
                    .and_then(Value::as_array)
                    .map(|arr| {
                        arr.iter()
                            .filter(|it| {
                                !keep_pinned
                                    || !it.get("pinned").and_then(Value::as_bool).unwrap_or(false)
                            })
                            .filter_map(|it| it.get("id").and_then(Value::as_u64))
                            .collect::<Vec<_>>()
                    })
                    .unwrap_or_default()
            } else {
                Vec::new()
            };
            let removed = coord.clipboard_mgr().clear_history(keep_pinned);
            if removed > 0 && !snapshot_before.is_empty() {
                push_undo_toast_if_soft_deleted(coord, snapshot_before);
            }
            refresh_current_clipboard_view(coord, 0);
            push_groups_snapshot(coord);
        }
        "restoreTrashItems" => {
            let ids = parse_u64_ids(p);
            if !ids.is_empty() {
                let _ = coord.clipboard_mgr().restore_trash_items(&ids);
                refresh_current_clipboard_view(coord, 0);
                push_groups_snapshot(coord);
            }
        }
        "restoreAllTrash" => {
            let _ = coord.clipboard_mgr().restore_all_trash();
            refresh_current_clipboard_view(coord, 0);
            push_groups_snapshot(coord);
        }
        "purgeTrashItems" => {
            let ids = parse_u64_ids(p);
            if !ids.is_empty() {
                let _ = coord.clipboard_mgr().purge_trash_items(&ids);
                refresh_current_clipboard_view(coord, 0);
            }
        }
        "emptyTrash" => {
            let _ = coord.clipboard_mgr().empty_trash();
            refresh_current_clipboard_view(coord, 0);
        }

        // ── 5. 分组 CRUD / 备注双向同步 / 内联编辑 ──
        "createGroup" => {
            if let Some(name) = p.get("name").and_then(Value::as_str) {
                let _ = coord.clipboard_mgr().create_group(name);
                push_groups_snapshot(coord);
            }
        }
        "renameGroup" => {
            if let (Some(id), Some(name)) = (
                p.get("id").and_then(Value::as_str),
                p.get("name").and_then(Value::as_str),
            ) {
                let _ = coord.clipboard_mgr().rename_group(id, name);
                push_groups_snapshot(coord);
            }
        }
        "deleteGroup" => {
            if let Some(id) = p.get("id").and_then(Value::as_str) {
                let _ = coord.clipboard_mgr().delete_group(id);
                if let Ok(mut g) = bridge_ui_state().lock()
                    && g.last_group_id == id
                {
                    g.last_group_id.clear();
                }
                push_groups_snapshot(coord);
                refresh_current_clipboard_view(coord, 0);
            }
        }
        "setItemsGroup" => {
            let ids = parse_u64_ids(p);
            let gid = p.get("groupId").and_then(Value::as_str).unwrap_or("");
            if !ids.is_empty() {
                let _ = coord.clipboard_mgr().set_items_group(&ids, gid);
                push_groups_snapshot(coord);
                refresh_current_clipboard_view(coord, 0);
            }
        }
        "setItemNote" => {
            if let Some(id) = p.get("id").and_then(Value::as_u64) {
                let note = p.get("note").and_then(Value::as_str).unwrap_or("");
                if coord.clipboard_mgr().set_item_note(id, note) {
                    sync_clipboard_note_to_pins(coord, id, note);
                    refresh_current_clipboard_view(coord, 0);
                }
            }
        }
        "updateItemText" => {
            if let (Some(id), Some(text)) = (
                p.get("id").and_then(Value::as_u64),
                p.get("text").and_then(Value::as_str),
            ) && coord.clipboard_mgr().update_item_text(id, text)
            {
                refresh_current_clipboard_view(coord, 0);
                if let Some(item) = coord.clipboard_mgr().get_item_json(id) {
                    send_clipboard_cmd(coord, "setItemDetail", json!({ "id": id, "item": item }));
                }
            }
        }

        // ── 6. 列表密度 / 隐藏置顶 / 预览分栏与简洁模式自适应窗宽 ──
        "updateHidePinned" => {
            if let Some(hide_pinned) = p.get("hidePinned").and_then(Value::as_bool) {
                let mut s = coord.clipboard_mgr().get_settings();
                s.hide_pinned_in_other_categories = hide_pinned;
                let updated = coord.clipboard_mgr().update_settings(s);
                persist_and_broadcast_clipboard_settings(coord, &updated);
                refresh_current_clipboard_view(coord, 0);
            }
        }
        "setListDensity" => {
            if let Some(raw_d) = p.get("density").and_then(Value::as_str) {
                let norm_d = normalize_list_density(raw_d);
                let mut s = coord.clipboard_mgr().get_settings();
                if let Some(raw_cat) = p.get("category").and_then(Value::as_str)
                    && let Some(canon_cat) = normalize_density_category(raw_cat)
                    && s.remember_density_per_category
                {
                    s.list_density_by_category
                        .insert(canon_cat.to_string(), norm_d);
                } else {
                    s.list_density = norm_d;
                }
                let updated = coord.clipboard_mgr().update_settings(s);
                persist_and_broadcast_clipboard_settings(coord, &updated);
            }
        }
        "resolveDensityScopeHint" => {
            let enable_per_cat = p
                .get("enablePerCategory")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let mut s = coord.clipboard_mgr().get_settings();
            s.density_scope_hint_dismissed = true;
            s.remember_density_per_category = enable_per_cat;
            if enable_per_cat
                && let (Some(raw_cat), Some(raw_den)) = (
                    p.get("category").and_then(Value::as_str),
                    p.get("density").and_then(Value::as_str),
                )
                && let Some(canon_cat) = normalize_density_category(raw_cat)
            {
                s.list_density_by_category
                    .insert(canon_cat.to_string(), normalize_list_density(raw_den));
            }
            let updated = coord.clipboard_mgr().update_settings(s);
            persist_and_broadcast_clipboard_settings(coord, &updated);
        }
        "setShowPreviewPane" => {
            if let Some(show) = p.get("show").and_then(Value::as_bool) {
                let mut s = coord.clipboard_mgr().get_settings();
                s.show_preview_pane = show;
                if show {
                    s.minimal_mode = false;
                }
                if !s.lock_window_bounds {
                    s.window_width_dip = if show {
                        s.split_pane_width_dip
                    } else {
                        s.single_pane_width_dip
                    };
                }
                let updated = coord.clipboard_mgr().update_settings(s);
                persist_and_broadcast_clipboard_settings(coord, &updated);
                apply_adaptive_mode_width_resize(coord, &updated);
            }
        }
        "setMinimalMode" => {
            if let Some(minimal) = p.get("minimal").and_then(Value::as_bool) {
                let mut s = coord.clipboard_mgr().get_settings();
                s.minimal_mode = minimal;
                if !s.lock_window_bounds {
                    s.window_width_dip = if minimal || !s.show_preview_pane {
                        s.single_pane_width_dip
                    } else {
                        s.split_pane_width_dip
                    };
                }
                let updated = coord.clipboard_mgr().update_settings(s);
                persist_and_broadcast_clipboard_settings(coord, &updated);
                apply_adaptive_mode_width_resize(coord, &updated);
            }
        }

        // ── 7. 粘贴队列全套 13 条面板协议 ──
        "queueToggleRecord" => {
            sync_system_clipboard_if_needed(coord);
            let _ = coord.clipboard_mgr().paste_queue().toggle_recording();
            let _ = sync_paste_queue_state_everywhere(coord);
            if p.get("hideAfter").and_then(Value::as_bool).unwrap_or(false) {
                hide_clipboard_window_and_mark(coord, "queueToggleRecord");
            }
        }
        "queueEnqueueIds" | "enqueueQueue" | "queue" => {
            let mut ids = parse_u64_ids(p);
            if ids.is_empty()
                && let Some(id) = p.get("id").and_then(Value::as_u64)
            {
                ids.push(id);
            }
            let append = p.get("append").and_then(Value::as_bool).unwrap_or(true);
            if !ids.is_empty() {
                let _ = coord.clipboard_mgr().enqueue_history_ids(&ids, append);
                let _ = sync_paste_queue_state_everywhere(coord);
                if p.get("hideAfter").and_then(Value::as_bool).unwrap_or(false) {
                    hide_clipboard_window_and_mark(coord, "queueEnqueueIds");
                }
            }
        }
        "queueEnqueueSplitLines" => {
            let text = p.get("text").and_then(Value::as_str).unwrap_or("");
            let append = p.get("append").and_then(Value::as_bool).unwrap_or(false);
            if !text.is_empty() {
                let _ = coord
                    .clipboard_mgr()
                    .paste_queue()
                    .enqueue_split_lines(text, append);
                let _ = sync_paste_queue_state_everywhere(coord);
            }
        }
        "queuePasteNext" => {
            let _ = execute_paste_queue_next(coord, p);
        }
        "queueAutoFillTab" => {
            let _ = execute_paste_queue_auto_fill_tab(coord, p);
        }
        "queueStopAutoFill" => {
            let _ = stop_paste_queue_auto_fill(coord);
        }
        "queueStepBack" => {
            let _ = coord.clipboard_mgr().paste_queue().step_back();
            let _ = sync_paste_queue_state_everywhere(coord);
        }
        "queueSkipNext" => {
            let _ = coord.clipboard_mgr().paste_queue().skip_next();
            let _ = sync_paste_queue_state_everywhere(coord);
        }
        "queueSetLoopMode" => {
            let loop_mode = p.get("loopMode").and_then(Value::as_bool).unwrap_or(false);
            coord.clipboard_mgr().paste_queue().set_loop_mode(loop_mode);
            let _ = sync_paste_queue_state_everywhere(coord);
        }
        "queueJumpTo" => {
            if let Some(idx) = p.get("index").and_then(Value::as_u64) {
                let _ = coord.clipboard_mgr().paste_queue().jump_to(idx as usize);
                let _ = sync_paste_queue_state_everywhere(coord);
            }
        }
        "queueRemoveItem" => {
            let qid = p
                .get("queueItemId")
                .and_then(|v| {
                    v.as_u64()
                        .or_else(|| v.as_str().and_then(|s| s.parse::<u64>().ok()))
                })
                .unwrap_or(0);
            if qid != 0 {
                let _ = coord
                    .clipboard_mgr()
                    .paste_queue()
                    .remove_by_queue_item_id(qid);
                let _ = sync_paste_queue_state_everywhere(coord);
            }
        }
        "queueMoveItem" => {
            if let (Some(from_i), Some(to_i)) = (
                p.get("fromIndex").and_then(Value::as_u64),
                p.get("toIndex").and_then(Value::as_u64),
            ) {
                let _ = coord
                    .clipboard_mgr()
                    .paste_queue()
                    .move_item(from_i as usize, to_i as usize);
                let _ = sync_paste_queue_state_everywhere(coord);
            }
        }
        "queueClear" => {
            crate::clipboard_win32_focus::cancel_serial_queue_delivery(true);
            overlay_nav::reset_paste_queue_hijack_flags();
            if let Ok(g) = bridge_ui_state().lock() {
                g.auto_fill_cancel.store(true, Ordering::Release);
            }
            coord.clipboard_mgr().paste_queue().clear();
            let _ = sync_paste_queue_state_everywhere(coord);
        }

        // ── 8. 窗口生命周期 / 失焦隐藏 / 位置尺寸记忆 / 固定落位 / 分栏比例 ──
        "windowActivated" => {
            let prev_hwnd = p.get("prevHwnd").and_then(Value::as_i64).unwrap_or(0) as isize;
            let validated_prev = if prev_hwnd != 0 {
                normalize_valid_target_hwnd(HWND(prev_hwnd as *mut c_void), None)
                    .map(|h| h.0 as isize)
            } else {
                None
            };
            if let Ok(mut g) = bridge_ui_state().lock() {
                g.focused = true;
                g.pending_reveal = false;
                if let Some(valid) = validated_prev {
                    g.previous_foreground_hwnd = valid;
                }
            }
            // 窗口已真正获焦，解除无焦点导航钩子防止干扰输入框键入或 Esc
            overlay_nav::set_keyboard_nav_armed(false);
            overlay_nav::clear_consumed_nav_vks();
        }
        "showAck" => {
            let ack_epoch = p.get("showEpoch").and_then(Value::as_u64);
            clear_clipboard_pending_reveal(ack_epoch);
        }
        "windowDeactivated" => {
            let event_epoch = p.get("showEpoch").and_then(Value::as_u64).unwrap_or(0);
            let in_focus_grace = overlay_nav::is_interactive_focus_grace_active(monotonic_ms());
            let is_fresh = if let Ok(mut g) = bridge_ui_state().lock() {
                if event_epoch != 0 && g.current_show_epoch != 0 && event_epoch < g.current_show_epoch
                {
                    false
                } else {
                    if !in_focus_grace {
                        g.focused = false;
                    }
                    g.pending_reveal = false;
                    g.visible
                }
            } else {
                false
            };
            if is_fresh {
                // 延迟二次校验前台并遵守全部宽限（200ms show / 350ms interactive focus / 1200ms drag / 1200ms keep-open paste / IME 防闪关）
                overlay_nav::schedule_deferred_deactivate_hide_check(coord, event_epoch);
            }
        }
        "boundsChanged" => {
            let left = p.get("left").and_then(Value::as_i64).unwrap_or(0) as i32;
            let top = p.get("top").and_then(Value::as_i64).unwrap_or(0) as i32;
            let right = p.get("right").and_then(Value::as_i64).unwrap_or(0) as i32;
            let bottom = p.get("bottom").and_then(Value::as_i64).unwrap_or(0) as i32;
            let dpi = p.get("dpi").and_then(Value::as_u64).unwrap_or(96).max(96) as u32;
            let maximized = p.get("maximized").and_then(Value::as_bool).unwrap_or(false);
            if right - left >= 300 && bottom - top >= 240 && !maximized {
                if let Ok(mut g) = bridge_ui_state().lock() {
                    g.last_window_rect = Some((left, top, right, bottom));
                    g.last_window_dpi = dpi;
                }
                let mut s = coord.clipboard_mgr().get_settings();
                let persist_size = overlay_nav::should_persist_interactive_resize(
                    &s.window_position_mode,
                    s.lock_window_bounds,
                );
                let persist_anchor = s.window_position_mode == "remember_last";
                if persist_size || persist_anchor {
                    let scale = (dpi as f32) / 96.0;
                    let w_dip =
                        (((right - left) as f32) / scale).round().clamp(380.0, 2400.0) as i32;
                    let h_dip =
                        (((bottom - top) as f32) / scale).round().clamp(360.0, 1600.0) as i32;
                    if persist_size {
                        s.window_width_dip = w_dip;
                        s.window_height_dip = h_dip;
                        if overlay_nav::is_effective_single_pane_mode(
                            s.show_preview_pane,
                            s.minimal_mode,
                        ) {
                            s.single_pane_width_dip = w_dip.clamp(380, 1200);
                        } else {
                            s.split_pane_width_dip = w_dip.clamp(560, 2400);
                        }
                    }
                    let mut rel_anchor: Option<(f64, f64)> = None;
                    if persist_anchor {
                        let (dev, work, _) = resolve_monitor_device_for_point(
                            (left + right) / 2,
                            (top + bottom) / 2,
                        );
                        let avail_w = (work.2 - work.0 - (right - left)).max(1) as f64;
                        let avail_h = (work.3 - work.1 - (bottom - top)).max(1) as f64;
                        let rel_x = (((left - work.0) as f64) / avail_w).clamp(0.0, 1.0);
                        let rel_y = (((top - work.1) as f64) / avail_h).clamp(0.0, 1.0);
                        s.has_last_anchor = true;
                        s.last_x = left;
                        s.last_y = top;
                        s.last_monitor_device = dev;
                        rel_anchor = Some((rel_x, rel_y));
                    }
                    let updated = coord.clipboard_mgr().update_settings(s);
                    if let Ok(mut val) = serde_json::to_value(&updated) {
                        if let (Some(obj), Some((rel_x, rel_y))) =
                            (val.as_object_mut(), rel_anchor)
                        {
                            obj.insert("lastRelX".to_string(), json!(rel_x));
                            obj.insert("lastRelY".to_string(), json!(rel_y));
                        }
                        let _ = coord
                            .config_store()
                            .merge_patch(&json!({ "clipboard": val }), "/clipboard");
                        coord.notify_domain_sync("/clipboard");
                    }
                    if persist_size {
                        push_clipboard_settings_to_gpui(coord);
                    }
                }
            }
        }
        "maximizeChanged" => {
            if let Some(m) = p.get("maximized").and_then(Value::as_bool)
                && let Ok(mut g) = bridge_ui_state().lock()
            {
                g.maximized = m;
            }
            send_clipboard_cmd(coord, "setWindowState", build_window_state_payload(coord));
        }
        "sizeMoveBegin" => {
            if let Ok(mut g) = bridge_ui_state().lock() {
                g.in_size_move = true;
            }
            if coord
                .registry()
                .resident_pid(ResidentRole::OverlayHost)
                .is_some()
            {
                let _ = coord.registry().send_resident_envelope(
                    ResidentRole::OverlayHost,
                    &HostEnvelope::cmd("clipboard", "hoverPreviewHide", json!({})),
                    OutboundPriority::ControlHigh,
                );
            }
        }
        "sizeMoveEnd" => {
            if let Ok(mut g) = bridge_ui_state().lock() {
                g.in_size_move = false;
            }
        }
        "dpiChanged" => {
            if let Some(dpi) = p.get("dpi").and_then(Value::as_u64)
                && let Ok(mut g) = bridge_ui_state().lock()
            {
                g.last_window_dpi = (dpi as u32).max(96);
            }
        }
        "osEndSession" => {
            coord.clipboard_mgr().flush_durable();
        }
        "toggleFixedPlacement" => {
            let mut s = coord.clipboard_mgr().get_settings();
            if s.window_position_mode == "fixed" && s.has_fixed_anchor {
                s.window_position_mode = "follow_mouse".to_string();
                let updated = coord.clipboard_mgr().update_settings(s);
                persist_and_broadcast_clipboard_settings(coord, &updated);
                send_clipboard_cmd(coord, "setWindowState", build_window_state_payload(coord));
            } else {
                let (captured, _) = capture_fixed_placement_from_live_window(coord);
                if !captured {
                    s.window_position_mode = "fixed".to_string();
                    let updated = coord.clipboard_mgr().update_settings(s);
                    persist_and_broadcast_clipboard_settings(coord, &updated);
                    send_clipboard_cmd(coord, "setWindowState", build_window_state_payload(coord));
                }
            }
        }
        "setWindowPinned" => {
            let next_pinned = p.get("pinned").and_then(Value::as_bool).unwrap_or(false);
            if let Ok(mut g) = bridge_ui_state().lock() {
                g.pinned = next_pinned;
            }
            // 对齐 main always-on-top: true 与 #22 契约：可见剪贴板窗始终保持 HWND_TOPMOST，
            // setWindowPinned 仅控制失焦/粘贴是否自动隐藏，取消图钉绝不撤掉 Topmost 防止瞬时掉到底层。
            if next_pinned {
                send_clipboard_cmd(coord, "setTopmost", json!({ "topmost": true }));
            }
            send_clipboard_cmd(coord, "setWindowState", build_window_state_payload(coord));
        }
        "toggleMaximize" => {
            let next_max = if let Ok(mut g) = bridge_ui_state().lock() {
                g.maximized = !g.maximized;
                g.maximized
            } else {
                false
            };
            send_clipboard_cmd(coord, "setWindowState", build_window_state_payload(coord));
            if !next_max
                && let Ok(g) = bridge_ui_state().lock()
                && let Some((l, t, r, b)) = g.last_window_rect
            {
                send_clipboard_cmd(
                    coord,
                    "applyBounds",
                    json!({ "left": l, "top": t, "right": r, "bottom": b, "maximized": false }),
                );
            }
        }
        "splitRatioChanged" => {
            if let Some(ratio) = p.get("ratio").and_then(Value::as_f64)
                && ratio.is_finite()
            {
                let mut s = coord.clipboard_mgr().get_settings();
                s.split_ratio = (ratio as f32).clamp(0.30, 0.75);
                let updated = coord.clipboard_mgr().update_settings(s);
                let _ = coord
                    .config_store()
                    .set_value("/clipboard/splitRatio", json!(updated.split_ratio));
            }
        }

        // ── 9. 方案 A 原生 OLE 拖出 + 智能落点粘贴 / 三入口拖出贴图 ──
        "nativeDragStarted" => {
            if let Ok(mut g) = bridge_ui_state().lock() {
                g.in_native_drag = true;
            }
            if coord
                .registry()
                .resident_pid(ResidentRole::OverlayHost)
                .is_some()
            {
                let _ = coord.registry().send_resident_envelope(
                    ResidentRole::OverlayHost,
                    &HostEnvelope::cmd("clipboard", "hoverPreviewHide", json!({})),
                    OutboundPriority::ControlHigh,
                );
            }
        }
        "nativeDragFinished" => {
            let id = p.get("id").and_then(Value::as_u64).unwrap_or(0);
            let mut ids = parse_u64_ids(p);
            if ids.is_empty() && id != 0 {
                ids.push(id);
            }
            let separator = p
                .get("separator")
                .and_then(Value::as_str)
                .unwrap_or("\n")
                .to_string();
            let (delivered, need_smart_paste) = classify_native_drag_finished(p);
            let target_root = p.get("targetRootHwnd").and_then(Value::as_i64).unwrap_or(0) as isize;
            let source_hwnd = p.get("sourceHwnd").and_then(Value::as_i64).unwrap_or(0) as isize;
            let drop_x = p.get("dropX").and_then(Value::as_i64).unwrap_or(0) as i32;
            let drop_y = p.get("dropY").and_then(Value::as_i64).unwrap_or(0) as i32;
            let term_raw = p.get("terminalKind").and_then(Value::as_u64).unwrap_or(0) as u8;
            let is_web_host = p
                .get("isMultiProcessWebHost")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let preserve_inline_edit = p
                .get("preserveInlineEdit")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let target_is_higher_il = p
                .get("targetIsHigherIl")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let target_exe_hint = p
                .get("targetExeLower")
                .and_then(Value::as_str)
                .unwrap_or("");

            let s = coord.clipboard_mgr().get_settings();
            let pinned = if let Ok(mut g) = bridge_ui_state().lock() {
                g.in_native_drag = false;
                g.last_native_drag_end_ms = monotonic_ms();
                if delivered && (g.pinned || s.keep_open_after_drag) {
                    g.drag_session_hold = true;
                }
                g.pinned
            } else {
                false
            };

            if delivered
                && target_root != 0
                && let Ok(mut g) = bridge_ui_state().lock()
            {
                g.previous_foreground_hwnd = target_root;
            }

            let keep_open = pinned || s.keep_open_after_drag;

            // 关键时序防竞态：必须先完成隐藏再触发第二引擎物理单击，彻底杜绝单击打中未隐藏面板！
            if delivered {
                if keep_open {
                    send_clipboard_cmd(coord, "setTopmost", json!({ "topmost": true }));
                    send_clipboard_cmd(coord, "setNoActivate", json!({ "noActivate": true }));
                } else {
                    hide_clipboard_window_and_mark(coord, "nativeDragFinished");
                }
            }

            if need_smart_paste && !ids.is_empty() && target_root != 0 {
                let mut terminal_kind = smart_drop_paste::TerminalPasteKind::from_u8(term_raw);
                if !terminal_kind.is_terminal() && !target_exe_hint.is_empty() {
                    let root_cls = crate::clipboard_win32_focus::query_window_class_name_pub(
                        windows::Win32::Foundation::HWND(target_root as *mut std::ffi::c_void),
                    );
                    terminal_kind =
                        smart_drop_paste::classify_terminal_paste_target(&root_cls, target_exe_hint);
                }
                if s.promote_on_paste {
                    let base_ms = now_unix_ms();
                    for (idx, &item_id) in ids.iter().rev().enumerate() {
                        let _ = coord
                            .clipboard_mgr()
                            .touch_item(item_id, base_ms.saturating_add(idx as u64 + 1));
                    }
                }
                smart_drop_paste::schedule_smart_drop_paste_batch_v2(
                    Arc::clone(coord.clipboard_mgr()),
                    ids,
                    separator,
                    s.plain_text_by_default,
                    smart_drop_paste::SmartDropPasteRequest {
                        target_root_hwnd: target_root,
                        drop_x,
                        drop_y,
                        source_clipboard_hwnd: source_hwnd,
                        terminal_kind,
                        is_multiprocess_web_host: is_web_host,
                        preserve_inline_edit,
                        keep_open_restore_topmost: keep_open,
                        wait_source_hidden: !keep_open,
                        target_is_higher_il,
                        keyboard_hook: Some(Arc::clone(coord.keyboard_hook())),
                    },
                );
            }
        }
        "pinDragStarted" => {
            if let Ok(mut g) = bridge_ui_state().lock() {
                g.in_native_drag = true;
            }
            if coord
                .registry()
                .resident_pid(ResidentRole::OverlayHost)
                .is_some()
            {
                let _ = coord.registry().send_resident_envelope(
                    ResidentRole::OverlayHost,
                    &HostEnvelope::cmd("clipboard", "hoverPreviewHide", json!({})),
                    OutboundPriority::ControlHigh,
                );
            }
        }
        "pinDragCommitted" => {
            if let Ok(mut g) = bridge_ui_state().lock() {
                g.in_native_drag = false;
            }
            let id = p.get("id").and_then(Value::as_u64).unwrap_or(0);
            let drop_x = p.get("dropX").and_then(Value::as_i64).unwrap_or(0) as i32;
            let drop_y = p.get("dropY").and_then(Value::as_i64).unwrap_or(0) as i32;
            if id != 0 {
                dispatch_pin_clipboard_item_to_overlay(
                    coord,
                    id,
                    false,
                    false,
                    Some((drop_x, drop_y)),
                );
            }
        }
        "pinDragCancelled" => {
            if let Ok(mut g) = bridge_ui_state().lock() {
                g.in_native_drag = false;
            }
        }

        "hideWindow" => {
            let event_epoch = p.get("showEpoch").and_then(Value::as_u64).unwrap_or(0);
            let stale = bridge_ui_state()
                .lock()
                .map(|g| event_epoch != 0 && g.current_show_epoch != 0 && event_epoch < g.current_show_epoch)
                .unwrap_or(false);
            if !stale {
                hide_clipboard_window_and_mark(coord, "ui");
            }
        }
        "windowReady" => {
            if let Some(hwnd_raw) = p
                .get("hwnd")
                .and_then(Value::as_i64)
                .filter(|&v| v != 0)
                .map(|v| v as isize)
            {
                set_active_clipboard_popup_hwnd(hwnd_raw);
            }
            clear_clipboard_pending_reveal(None);
        }
        "typingZonesChanged" => {
            let parse_rect = |key: &str| -> (i32, i32, i32, i32) {
                p.get(key)
                    .and_then(Value::as_array)
                    .filter(|arr| arr.len() >= 4)
                    .map(|arr| {
                        (
                            arr[0].as_i64().unwrap_or(0) as i32,
                            arr[1].as_i64().unwrap_or(0) as i32,
                            arr[2].as_i64().unwrap_or(0) as i32,
                            arr[3].as_i64().unwrap_or(0) as i32,
                        )
                    })
                    .unwrap_or((0, 0, 0, 0))
            };
            let search_rect = parse_rect("searchRect");
            let detail_rect = parse_rect("detailRect");
            let modal_typing = p
                .get("modalTyping")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            overlay_nav::update_cached_typing_zones(search_rect, detail_rect, modal_typing);
        }
        "requestFocus" | "requestInteractiveFocus" => {
            let explicit_hwnd = p
                .get("hwnd")
                .and_then(Value::as_i64)
                .filter(|&v| v != 0)
                .map(|v| v as isize);
            overlay_nav::request_clipboard_interactive_focus_with_hwnd(coord, explicit_hwnd);
        }
        "undoToastDismissed" => {
            overlay_nav::arm_undo_toast_deadline(0);
        }
        _ => {}
    }
}

/// 动态延迟查询 `shlwapi.dll::AssocQueryStringW`（零冷启动静态 DLL 导入），获取扩展名系统默认打开程序。
#[cfg(windows)]
fn query_system_associated_exe_for_path(image_path: &std::path::Path) -> Option<String> {
    use windows::Win32::Foundation::FreeLibrary;
    use windows::Win32::System::LibraryLoader::{
        GetProcAddress, LOAD_LIBRARY_SEARCH_SYSTEM32, LoadLibraryExW,
    };
    use windows::core::{PCSTR, PCWSTR};

    type PfnAssocQueryStringW = unsafe extern "system" fn(
        flags: u32,
        str_kind: i32,
        psz_assoc: *const u16,
        psz_extra: *const u16,
        psz_out: *mut u16,
        pcch_out: *mut u32,
    ) -> i32;
    const ASSOCSTR_EXECUTABLE: i32 = 2;

    let ext = image_path.extension()?.to_str()?.trim();
    if ext.is_empty() {
        return None;
    }
    let dot_ext: Vec<u16> = format!(".{ext}\0").encode_utf16().collect();
    let verb: Vec<u16> = "open\0".encode_utf16().collect();
    let dll_name: Vec<u16> = "shlwapi.dll\0".encode_utf16().collect();
    let hmod = unsafe {
        LoadLibraryExW(
            PCWSTR(dll_name.as_ptr()),
            None,
            LOAD_LIBRARY_SEARCH_SYSTEM32,
        )
    }
    .ok()?;
    let result = (|| -> Option<String> {
        let proc = unsafe { GetProcAddress(hmod, PCSTR(c"AssocQueryStringW".as_ptr().cast())) }?;
        let assoc_query: PfnAssocQueryStringW = unsafe { std::mem::transmute(proc) };
        let mut buf = vec![0u16; 1024];
        let mut len = buf.len() as u32;
        let hr = unsafe {
            assoc_query(
                0,
                ASSOCSTR_EXECUTABLE,
                dot_ext.as_ptr(),
                verb.as_ptr(),
                buf.as_mut_ptr(),
                &mut len,
            )
        };
        if hr < 0 || len == 0 {
            return None;
        }
        let actual = buf.iter().position(|&c| c == 0).unwrap_or(buf.len());
        let s = String::from_utf16_lossy(&buf[..actual]).trim().to_string();
        (!s.is_empty()).then_some(s)
    })();
    unsafe {
        let _ = FreeLibrary(hmod);
    }
    result
}

#[cfg(not(windows))]
fn query_system_associated_exe_for_path(_image_path: &std::path::Path) -> Option<String> {
    None
}

/// 异步在独立后台线程打开剪贴板图片条目（1:1 对齐 `v1.7.25`：动态查询系统关联，
/// 关联为内置看图器或未关联时走 Medium-IL 降权 `spawn_viewer_demoted` + `use_pv` 统计，
/// 第三方系统关联走降权 Shell 并在失败时平滑兜底内置看图器，绝不阻塞 IPC 读循环）。
pub(crate) fn open_clipboard_image_item_async(coord: &Arc<P1RuntimeCoordinator>, id: u64) {
    let Some(item) = coord.clipboard_mgr().get_item_json(id) else {
        return;
    };
    let Some(rel) = item
        .get("imageFile")
        .or_else(|| item.get("imagePath"))
        .or_else(|| item.get("blobFile"))
        .and_then(Value::as_str)
    else {
        return;
    };
    let full = resolve_blob_path(&coord.clipboard_mgr().blobs_dir(), rel);
    if !full.is_file() {
        t3k_warn!("openImageViewer skipped: blob file missing: {}", full.display());
        return;
    }
    let c = Arc::clone(coord);
    let _ = thread::Builder::new()
        .name("t3k-clip-open-viewer".to_string())
        .spawn(move || {
            let full_str = full.to_string_lossy().to_string();
            let assoc = query_system_associated_exe_for_path(&full);
            let strategy = resolve_image_open_strategy(
                assoc.as_deref(),
                crate::managed_registry::EXE_VIEWER,
            );
            match strategy {
                ImageOpenStrategy::BuiltinPicasaViewer => {
                    match c.registry().spawn_viewer_demoted(std::slice::from_ref(&full_str)) {
                        Ok(_) => {
                            let _ = c.stats().record_feature_usage_lock_free("use_pv");
                        }
                        Err(err) => {
                            t3k_warn!(
                                "openImageViewer spawn_viewer_demoted failed ({err}), falling back to system shell"
                            );
                            unsafe {
                                let _ = AllowSetForegroundWindow(ASFW_ANY);
                            }
                            let _ = crate::rpc_domains::search_shell::open_path_via_system_shell_demoted(
                                &full_str,
                            );
                        }
                    }
                }
                ImageOpenStrategy::SystemDefaultAssociation => {
                    unsafe {
                        let _ = AllowSetForegroundWindow(ASFW_ANY);
                    }
                    if let Err(err) =
                        crate::rpc_domains::search_shell::open_path_via_system_shell_demoted(
                            &full_str,
                        )
                    {
                        t3k_warn!(
                            "openImageViewer system association failed ({err}), falling back to builtin viewer"
                        );
                        if c.registry()
                            .spawn_viewer_demoted(std::slice::from_ref(&full_str))
                            .is_ok()
                        {
                            let _ = c.stats().record_feature_usage_lock_free("use_pv");
                        }
                    }
                }
            }
        });
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::composition::{HostBootConfig, HostCompositionRoot};
    use t3k_isolation::RuntimeNamespace;

    #[test]
    fn compute_clipboard_popup_rect_clamps_inside_work_area_across_dpi() {
        let work = (0, 0, 2560, 1400);
        let (l, t, r, b) =
            compute_clipboard_popup_rect((2550, 1390), work, 144, 760, 560, "follow_mouse", None);
        assert!(l >= work.0);
        assert!(t >= work.1);
        assert!(r <= work.2);
        assert!(b <= work.3);
        assert!(r - l >= 760);
        assert!(b - t >= 560);

        let (cl, ct, cr, cb) = compute_clipboard_popup_rect(
            (100, 100),
            (0, 0, 1920, 1040),
            96,
            760,
            560,
            "center",
            None,
        );
        assert_eq!(cr - cl, 760);
        assert_eq!(cb - ct, 560);
        assert_eq!(cl, (1920 - 760) / 2);
        assert_eq!(ct, (((1040 - 560) as f64) * 0.38) as i32);
    }

    #[test]
    fn exclude_pinned_never_hides_items_on_pinned_tab_and_respects_other_tabs() {
        // 开启「其他分类隐藏置顶」时：all/text/image/files/color 排除置顶，pinned 绝不排除
        assert!(!should_exclude_pinned_for_query("pinned", true, None));
        assert!(!should_exclude_pinned_for_query("pinned", true, Some(true)));
        assert!(should_exclude_pinned_for_query("all", true, None));
        assert!(should_exclude_pinned_for_query("text", true, None));
        assert!(should_exclude_pinned_for_query("image", true, None));
        assert!(!should_exclude_pinned_for_query("text", false, None));
    }

    #[test]
    fn parse_auto_paste_flag_honors_auto_paste_false_and_legacy_copy_only() {
        assert!(!parse_auto_paste_flag(&json!({ "autoPaste": false }), true));
        assert!(parse_auto_paste_flag(&json!({ "autoPaste": true }), false));
        assert!(!parse_auto_paste_flag(&json!({ "copyOnly": true }), true));
        assert!(parse_auto_paste_flag(&json!({}), true));
        assert!(!parse_auto_paste_flag(&json!({}), false));
    }

    #[test]
    fn pin_item_does_not_toggle_list_pin_and_queue_events_mutate_paste_queue() {
        let _guard = overlay_nav::test_global_focus_state_lock();
        let dir = std::env::temp_dir().join(format!("t3k_clip_bridge_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kClipBridge_{}", std::process::id());
        ns.allow_scm_service = false;
        let root = HostCompositionRoot::bootstrap(HostBootConfig::for_probe(ns, dir.clone()))
            .expect("bootstrap");
        let coord = root.coordinator();

        let id1 = coord.clipboard_mgr().ingest_text("hello world", "notepad.exe", None, None);
        let id2 = coord.clipboard_mgr().ingest_text("line1\nline2\nline3", "code.exe", None, None);
        assert!(id1 > 0 && id2 > 0);

        // pinItem 用于屏幕贴图，绝不能把列表条目置顶状态改掉
        handle_gpui_inbound_event(
            &coord,
            &HostEnvelope::event("clipboard", "pinItem", json!({ "id": id1 })),
        );
        let after_pin_item = coord.clipboard_mgr().get_item_json(id1).unwrap();
        assert_eq!(after_pin_item["pinned"].as_bool(), Some(false));

        // togglePin 才切换列表置顶
        handle_gpui_inbound_event(
            &coord,
            &HostEnvelope::event("clipboard", "togglePin", json!({ "id": id1 })),
        );
        let after_toggle_pin = coord.clipboard_mgr().get_item_json(id1).unwrap();
        assert_eq!(after_toggle_pin["pinned"].as_bool(), Some(true));

        // 粘贴队列 10+ 事件端到端流转
        handle_gpui_inbound_event(
            &coord,
            &HostEnvelope::event("clipboard", "queueToggleRecord", json!({})),
        );
        assert!(coord.clipboard_mgr().paste_queue().snapshot().recording);

        handle_gpui_inbound_event(
            &coord,
            &HostEnvelope::event(
                "clipboard",
                "queueEnqueueIds",
                json!({ "ids": [id1, id2], "append": false }),
            ),
        );
        assert_eq!(coord.clipboard_mgr().paste_queue().snapshot().items.len(), 2);

        handle_gpui_inbound_event(
            &coord,
            &HostEnvelope::event("clipboard", "queueSkipNext", json!({})),
        );
        assert_eq!(coord.clipboard_mgr().paste_queue().snapshot().current_index, 1);

        handle_gpui_inbound_event(
            &coord,
            &HostEnvelope::event("clipboard", "queueStepBack", json!({})),
        );
        assert_eq!(coord.clipboard_mgr().paste_queue().snapshot().current_index, 0);

        handle_gpui_inbound_event(
            &coord,
            &HostEnvelope::event("clipboard", "queueSetLoopMode", json!({ "loopMode": true })),
        );
        assert!(coord.clipboard_mgr().paste_queue().snapshot().loop_mode);

        handle_gpui_inbound_event(
            &coord,
            &HostEnvelope::event(
                "clipboard",
                "queueEnqueueSplitLines",
                json!({ "text": "a\nb\nc", "append": false }),
            ),
        );
        assert_eq!(coord.clipboard_mgr().paste_queue().snapshot().items.len(), 3);

        handle_gpui_inbound_event(
            &coord,
            &HostEnvelope::event("clipboard", "queueClear", json!({})),
        );
        assert!(coord.clipboard_mgr().paste_queue().snapshot().items.is_empty());

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn bidirectional_clipboard_note_sync_matches_by_item_id_and_content_hash() {
        let _guard = overlay_nav::test_global_focus_state_lock();
        let dir = std::env::temp_dir().join(format!("t3k_note_sync_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kNoteSync_{}", std::process::id());
        ns.allow_scm_service = false;
        let root = HostCompositionRoot::bootstrap(HostBootConfig::for_probe(ns, dir.clone()))
            .expect("bootstrap");
        let coord = root.coordinator();

        let rgba = vec![255u8, 0, 0, 255];
        let png = crate::clipboard_win32::encode_rgba_to_png(1, 1, &rgba).unwrap();
        let clip_id = coord
            .clipboard_mgr()
            .ingest_image_png(&png, 1, 1, "Tools3000.exe", "", None);
        assert!(clip_id > 0);
        let content_hash = coord
            .clipboard_mgr()
            .get_item_json(clip_id)
            .unwrap()["contentHash"]
            .as_str()
            .unwrap()
            .to_string();
        assert!(!content_hash.is_empty());

        // 模拟 P3 贴图建账（仅绑定 contentHash 而不带 clipboardItemId，测试哈希回退同步）
        coord.handle_resident_inbound(
            ResidentRole::OverlayHost,
            &HostEnvelope::event(
                "pin",
                "upsertBgraFrame",
                json!({
                    "pinId": 77,
                    "width": 1,
                    "height": 1,
                    "stride": 4,
                    "bgraBase64": "AAAA/w==",
                    "contentHash": content_hash,
                    "noteText": "",
                }),
            ),
        );

        // 1) 剪贴板 -> 贴图备注同步
        handle_gpui_inbound_event(
            &coord,
            &HostEnvelope::event(
                "clipboard",
                "setItemNote",
                json!({ "id": clip_id, "note": "来自剪贴板备注" }),
            ),
        );
        assert_eq!(
            coord.ledger().snapshot().pins[0].note_text,
            "来自剪贴板备注"
        );

        // 2) 贴图 -> 剪贴板备注同步（通过 contentHash 反向写回）
        coord.handle_resident_inbound(
            ResidentRole::OverlayHost,
            &HostEnvelope::event(
                "pin",
                "updateMetadata",
                json!({
                    "pinId": 77,
                    "noteText": "贴图侧已更新备注",
                }),
            ),
        );
        let updated_clip = coord.clipboard_mgr().get_item_json(clip_id).unwrap();
        assert_eq!(updated_clip["note"].as_str(), Some("贴图侧已更新备注"));

        // 3) 模拟真实 P3 F2 时序：先 upsertBgraFrame 写入新 noteText 再 updateMetadata，绝不得丢失反向同步
        coord.handle_resident_inbound(
            ResidentRole::OverlayHost,
            &HostEnvelope::event(
                "pin",
                "upsertBgraFrame",
                json!({
                    "pinId": 77,
                    "width": 1,
                    "height": 1,
                    "stride": 4,
                    "bgraBase64": "AAAA/w==",
                    "contentHash": content_hash,
                    "noteText": "真实F2先传帧再传元数据",
                }),
            ),
        );
        coord.handle_resident_inbound(
            ResidentRole::OverlayHost,
            &HostEnvelope::event(
                "pin",
                "updateMetadata",
                json!({
                    "pinId": 77,
                    "noteText": "真实F2先传帧再传元数据",
                }),
            ),
        );
        let updated_clip2 = coord.clipboard_mgr().get_item_json(clip_id).unwrap();
        assert_eq!(
            updated_clip2["note"].as_str(),
            Some("真实F2先传帧再传元数据")
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn native_drag_finished_status_codes_match_gpui_contract() {
        // 0 = FAILED_OR_SKIPPED, 1 = CANCELLED, 2 = DROPPED_BY_OLE, 3 = NEED_SMART_PASTE
        assert_eq!(
            classify_native_drag_finished(&json!({ "status": 0, "needSmartPaste": false })),
            (false, false)
        );
        assert_eq!(
            classify_native_drag_finished(&json!({ "status": 1, "needSmartPaste": false })),
            (false, false)
        );
        assert_eq!(
            classify_native_drag_finished(&json!({ "status": 2, "needSmartPaste": false })),
            (true, false)
        );
        assert_eq!(
            classify_native_drag_finished(&json!({ "status": 2 })),
            (true, false)
        );
        assert_eq!(
            classify_native_drag_finished(&json!({ "status": 3, "needSmartPaste": true })),
            (true, true)
        );
        assert_eq!(
            classify_native_drag_finished(&json!({ "status": 3 })),
            (true, true)
        );
    }

    #[test]
    fn save_image_shell_dialog_job_matches_p4_shell_dialog_request_schema() {
        let job = build_save_image_shell_dialog_job("note_demo.png");
        assert_eq!(job["mode"], json!("save_file"));
        assert_eq!(job["defaultFileName"], json!("note_demo.png"));
        assert_eq!(job["defaultExtension"], json!("png"));
        let filters = job["filters"].as_array().expect("filters array");
        assert_eq!(filters.len(), 2);
        assert_eq!(filters[0]["label"], json!("PNG Image"));
        assert_eq!(filters[0]["pattern"], json!("*.png"));

        assert_eq!(
            parse_shell_dialog_selected_path(&json!({
                "ok": true,
                "cancelled": false,
                "selectedPath": "C:\\tmp\\saved.png",
            })),
            Some("C:\\tmp\\saved.png".to_string())
        );
        assert_eq!(
            parse_shell_dialog_selected_path(&json!({
                "ok": true,
                "cancelled": true,
                "selectedPath": "C:\\tmp\\ignored.png",
            })),
            None
        );
    }

    #[test]
    fn clipboard_settings_enabled_toggle_syncs_with_plugins_without_rollback() {
        let dir = std::env::temp_dir().join(format!("t3k_clip_en_sync_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kClipEnSync_{}", std::process::id());
        ns.allow_scm_service = false;
        let root = HostCompositionRoot::bootstrap(HostBootConfig::for_probe(ns, dir.clone()))
            .expect("bootstrap");
        let coord = root.coordinator();

        // 先模拟历史状态 /plugins/clipboard/enabled = true
        let _ = coord
            .config_store()
            .set_value("/plugins/clipboard/enabled", json!(true));
        assert!(coord.clipboard_mgr().get_settings().enabled);

        // 从剪贴板设置页关闭 enabled：绝不可被 /plugins/clipboard/enabled 强制覆写回 true
        let resp = root.bridge().dispatch_sync(RpcRequest {
            method: "clipboard.updateSettings".to_string(),
            trace_id: "t-clip-off".to_string(),
            payload: json!({ "enabled": false }),
        });
        assert!(resp.ok);
        assert!(!coord.clipboard_mgr().get_settings().enabled);
        assert_eq!(
            coord.config_store().get_value("/plugins/clipboard/enabled"),
            Some(json!(false))
        );
        assert_eq!(
            coord.config_store().get_value("/clipboard/enabled"),
            Some(json!(false))
        );

        // 从功能模块页重新开启
        let resp_on = root.bridge().dispatch_sync(RpcRequest {
            method: "plugins.setEnabled".to_string(),
            trace_id: "t-plug-on".to_string(),
            payload: json!({ "id": "clipboard", "enabled": true }),
        });
        assert!(resp_on.ok);
        assert!(coord.clipboard_mgr().get_settings().enabled);
        assert_eq!(
            coord.config_store().get_value("/clipboard/enabled"),
            Some(json!(true))
        );

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sidecar_exists_for_image_detects_real_markup_sidecar_store_files() {
        let dir = std::env::temp_dir().join(format!("t3k_sidecar_det_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kSidecarDet_{}", std::process::id());
        ns.allow_scm_service = false;
        let root = HostCompositionRoot::bootstrap(HostBootConfig::for_probe(ns, dir.clone()))
            .expect("bootstrap");
        let coord = root.coordinator();

        let rgba = vec![
            10u8, 20, 30, 255, 40, 50, 60, 255, 70, 80, 90, 255, 100, 110, 120, 255,
        ];
        let png = crate::clipboard_win32::encode_rgba_to_png(2, 2, &rgba).unwrap();
        let clip_id = coord
            .clipboard_mgr()
            .ingest_image_png(&png, 2, 2, "Tools3000.exe", "", None);
        let item = coord.clipboard_mgr().get_item_json(clip_id).unwrap();
        assert!(!sidecar_exists_for_image(&coord, &item));

        let sidecar_dir = sidecar_probe::resolve_canonical_sidecar_dir(coord.data_dir());
        assert_eq!(
            sidecar_dir,
            coord.data_dir().join(t3k_capture_markup::constants::SIDECAR_SUBDIR_NAME)
        );
        let store = t3k_capture_markup::MarkupSidecarStore::new(
            sidecar_dir.clone(),
            Arc::clone(coord.config_store()),
        );
        let bgra = t3k_capture_markup::sidecar::decode_png_bytes_to_bgra(&png).unwrap();
        let elem = t3k_capture_markup::MarkupElement {
            tool: t3k_capture_markup::MarkupTool::Rectangle,
            ..Default::default()
        };
        let saved = store.save_sidecar(&bgra, &bgra, &[elem]).unwrap();
        assert!(saved.saved);
        assert!(sidecar_exists_for_image(&coord, &item));

        // 列表快照批量注入 hasSidecar 必须实时命中
        let mut snap = coord.clipboard_mgr().query_items_json("", "all", "", 20, 0, false);
        sidecar_probe::hydrate_snapshot_sidecar_flags(&coord, &mut snap);
        assert_eq!(snap["items"][0]["hasSidecar"], json!(true));

        // 剪贴板重标注发往 P3 的载荷必须满足 standalone=true、规范 sidecarDir 且严禁包含 pinId
        let _ = coord
            .config_store()
            .set_value("/capture/reannotateClipboardPolicy", json!("replace_base"));
        let reedit_payload = sidecar_probe::build_clipboard_reedit_payload(&coord, clip_id, &item)
            .expect("reedit payload");
        assert_eq!(reedit_payload["standalone"], json!(true));
        assert!(reedit_payload.get("pinId").is_none(), "clipboard reedit must never carry pinId");
        assert_eq!(reedit_payload["sourceClipboardId"], json!(clip_id));
        assert_eq!(reedit_payload["replaceSameBase"], json!(true));
        assert_eq!(
            reedit_payload["sidecarDir"],
            json!(sidecar_dir.display().to_string())
        );
        assert_eq!(reedit_payload["baseGroupKey"], json!(saved.base_hash));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn monitor_geometry_parses_nested_rect_and_work_area_and_auto_focus_respects_preserve_focus() {
        let secondary = json!({
            "deviceName": "\\\\.\\DISPLAY2",
            "dpi": 144,
            "scale": 1.5,
            "rect": { "x": -1920, "y": 0, "w": 1920, "h": 1080 },
            "workArea": { "x": -1920, "y": 0, "w": 1920, "h": 1032 }
        });
        let geom = parse_monitor_geometry(&secondary).expect("nested rect/workArea parsed");
        assert_eq!(geom.device_name, "\\\\.\\DISPLAY2");
        assert_eq!(geom.rect, (-1920, 0, 0, 1080));
        assert_eq!(geom.work_area, (-1920, 0, 0, 1032));
        assert_eq!(geom.dpi, 144);

        let legacy = json!({
            "name": "DISPLAY1",
            "left": 0,
            "top": 0,
            "width": 2560,
            "height": 1440,
            "workLeft": 0,
            "workTop": 40,
            "workRight": 2560,
            "workBottom": 1440,
            "scale": 1.25
        });
        let legacy_geom = parse_monitor_geometry(&legacy).expect("legacy flat monitor parsed");
        assert_eq!(legacy_geom.work_area, (0, 40, 2560, 1440));
        assert_eq!(legacy_geom.dpi, 120);

        assert!(should_auto_focus_search_on_show(true, false));
        assert!(!should_auto_focus_search_on_show(true, true));
        assert!(!should_auto_focus_search_on_show(false, false));

        // pending_reveal 置位后可通过 showAck 精准清除，且旧 epoch 不可误清当前 epoch
        {
            let mut g = bridge_ui_state().lock().unwrap();
            g.current_show_epoch = 42;
            g.pending_reveal = true;
            g.pending_reveal_since_ms = monotonic_ms();
        }
        assert!(is_clipboard_pending_reveal());
        clear_clipboard_pending_reveal(Some(41));
        assert!(is_clipboard_pending_reveal());
        clear_clipboard_pending_reveal(Some(42));
        assert!(!is_clipboard_pending_reveal());
    }

    #[test]
    fn request_focus_and_window_activated_disarm_overlay_nav_and_enable_focus_grace() {
        let _guard = overlay_nav::test_global_focus_state_lock();
        let dir = std::env::temp_dir().join(format!("t3k_req_focus_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kReqFocus_{}", std::process::id());
        ns.allow_scm_service = false;
        let root = HostCompositionRoot::bootstrap(HostBootConfig::for_probe(ns, dir.clone()))
            .expect("bootstrap");
        let coord = root.coordinator();

        // 模拟以 preserve_focus=true 无焦态呼出
        {
            let mut g = bridge_ui_state().lock().unwrap();
            g.visible = true;
            g.focused = false;
            g.current_show_epoch = 77;
        }
        overlay_nav::set_keyboard_nav_armed(true);
        overlay_nav::arm_interactive_focus_grace(0);
        assert!(overlay_nav::is_keyboard_nav_armed());

        // 1. 收到 GPUI 上行 typingZonesChanged 同步物理打字热区（且绝不重新武装无焦导航）
        overlay_nav::set_keyboard_nav_armed(false);
        handle_gpui_inbound_event(
            &coord,
            &HostEnvelope::event(
                "clipboard",
                "typingZonesChanged",
                json!({
                    "searchRect": [138, 12, 777, 72],
                    "detailRect": [660, 255, 1120, 710],
                    "modalTyping": false,
                }),
            ),
        );
        assert!(!overlay_nav::is_keyboard_nav_armed());
        overlay_nav::set_keyboard_nav_armed(true);

        // 2. 收到 GPUI 上行 requestFocus：立即解除无焦导航武装、置 focused=true 并开启过渡宽限
        handle_gpui_inbound_event(
            &coord,
            &HostEnvelope::event("clipboard", "requestFocus", json!({})),
        );
        assert!(!overlay_nav::is_keyboard_nav_armed());
        assert!(overlay_nav::is_interactive_focus_grace_active(monotonic_ms()));
        assert!(bridge_ui_state().lock().unwrap().focused);

        // 3. 即便发生异常 rearm，收到 windowActivated 亦立即解除无焦导航武装
        overlay_nav::set_keyboard_nav_armed(true);
        handle_gpui_inbound_event(
            &coord,
            &HostEnvelope::event("clipboard", "windowActivated", json!({})),
        );
        assert!(!overlay_nav::is_keyboard_nav_armed());
        assert!(bridge_ui_state().lock().unwrap().focused);

        // 清理全局状态以免串扰并发用例
        hide_clipboard_window_and_mark(&coord, "testCleanup");
        assert!(!overlay_nav::is_keyboard_nav_armed());
        assert!(!overlay_nav::is_interactive_focus_grace_active(monotonic_ms()));
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn paste_target_priority_and_window_ready_guard_prevent_stale_or_invalid_hwnd() {
        let _guard = overlay_nav::test_global_focus_state_lock();

        // 1. 显式 targetHwnd 始终最优先
        assert_eq!(resolve_clipboard_paste_target_priority(100, true, 200, 300), 100);
        // 2. 剪贴板此前持焦 (was_focused=true) 且前序外部窗有效非最小化 -> 优先归焦前序目标窗
        assert_eq!(resolve_clipboard_paste_target_priority(0, true, 200, 300), 200);
        // 3. 无焦悬浮态 (was_focused=false) -> 采用实时/兜底解析结果
        assert_eq!(resolve_clipboard_paste_target_priority(0, false, 200, 300), 300);
        // 4. 持焦但前序窗失效 (0) -> 平滑回落至 fallback
        assert_eq!(resolve_clipboard_paste_target_priority(0, true, 0, 300), 300);

        // 5. windowActivated 收到伪造非法句柄时绝不覆写已有 previous_foreground_hwnd
        let dir = std::env::temp_dir().join(format!("t3k_win_ready_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kWinReady_{}", std::process::id());
        ns.allow_scm_service = false;
        let root = HostCompositionRoot::bootstrap(HostBootConfig::for_probe(ns, dir.clone()))
            .expect("bootstrap");
        let coord = root.coordinator();

        let prev_saved = active_clipboard_popup_hwnd();
        {
            let mut g = bridge_ui_state().lock().unwrap();
            g.previous_foreground_hwnd = 0x12345;
        }
        handle_gpui_inbound_event(
            &coord,
            &HostEnvelope::event("clipboard", "windowActivated", json!({ "prevHwnd": 0xDEAD })),
        );
        assert_eq!(
            bridge_ui_state().lock().unwrap().previous_foreground_hwnd,
            0x12345,
            "invalid prevHwnd must not overwrite previously captured valid target HWND"
        );

        handle_gpui_inbound_event(
            &coord,
            &HostEnvelope::event("clipboard", "windowReady", json!({ "hwnd": 0x5678 })),
        );
        assert_eq!(active_clipboard_popup_hwnd(), 0x5678);
        set_active_clipboard_popup_hwnd(prev_saved);
        hide_clipboard_window_and_mark(&coord, "testCleanup");
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn list_snapshot_inlines_untruncated_text_multifile_and_hashed_html_for_drag() {
        let dir = std::env::temp_dir().join(format!("t3k_drag_list_inline_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kDragInline_{}", std::process::id());
        ns.allow_scm_service = false;
        let root = HostCompositionRoot::bootstrap(HostBootConfig::for_probe(ns, dir.clone()))
            .expect("bootstrap");
        let coord = root.coordinator();

        // 1. >320 字富文本（带真实哈希 htmlFile）
        let long_text = format!("https://example.com/path?q={}", "x".repeat(420));
        let html = b"Version:0.9\r\nStartHTML:00000097\r\nEndHTML:00000140\r\nStartFragment:00000110\r\nEndFragment:00000130\r\n<b>rich</b>";
        let id_text = coord
            .clipboard_mgr()
            .ingest_text(&long_text, "chrome.exe", Some(html), None);
        assert_ne!(id_text, 0);

        // 2. >320 字多文件列表
        let files: Vec<String> = (1..=12)
            .map(|i| format!(r"C:\Workspace\Tools3000\DragFixture\long_sub_dir_{i:02}\sample_{i:02}.png"))
            .collect();
        let (id_files, _) = coord.clipboard_mgr().ingest_files(&files, "explorer.exe");
        assert_ne!(id_files, 0);

        // 校验列表快照直接携带完整 text，且经 P1->P2 桥接水合后携带真实哈希 htmlFile，无 320 字截断
        let mut snap = coord
            .clipboard_mgr()
            .query_items_json("", "all", "", 20, 0, false);
        hydrate_snapshot_rich_text_html_files(&coord, &mut snap);
        let items = snap["items"].as_array().expect("items array");
        let found_text = items
            .iter()
            .find(|it| it["id"].as_u64() == Some(id_text))
            .expect("long text item in list");
        assert_eq!(found_text["text"].as_str(), Some(long_text.as_str()));
        let html_file = found_text["htmlFile"].as_str().unwrap_or("");
        assert!(
            html_file.ends_with(".html") && !html_file.starts_with("item_"),
            "expected real hash htmlFile in list snapshot, got {html_file:?}"
        );

        let found_files = items
            .iter()
            .find(|it| it["id"].as_u64() == Some(id_files))
            .expect("multi-file item in list");
        let expected_joined = files.join("\n");
        assert!(expected_joined.len() > 320);
        assert_eq!(found_files["text"].as_str(), Some(expected_joined.as_str()));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn image_open_strategy_and_contextual_f3_pin_paste_align_with_v1725() {
        let exe = crate::managed_registry::EXE_VIEWER;
        assert_eq!(
            resolve_image_open_strategy(None, exe),
            ImageOpenStrategy::BuiltinPicasaViewer
        );
        assert_eq!(
            resolve_image_open_strategy(Some("  "), exe),
            ImageOpenStrategy::BuiltinPicasaViewer
        );
        assert_eq!(
            resolve_image_open_strategy(
                Some(r#""C:\Program Files\Tools3000\Tools3000_Picasa_Viewer.exe""#),
                exe
            ),
            ImageOpenStrategy::BuiltinPicasaViewer
        );
        assert_eq!(
            resolve_image_open_strategy(
                Some(r"C:\Program Files\Tools3000\tools3000_picasa_viewer.exe"),
                exe
            ),
            ImageOpenStrategy::BuiltinPicasaViewer
        );
        assert_eq!(
            resolve_image_open_strategy(Some(r"C:\Program Files\Honeyview\Honeyview.exe"), exe),
            ImageOpenStrategy::SystemDefaultAssociation
        );

        // 上下文 F3 贴图：剪贴板可见且有选中图片，非置顶或已获焦 -> 消费并贴出该图
        assert_eq!(
            should_consume_contextual_clipboard_pin_paste(true, false, false, 42),
            Some(42)
        );
        assert_eq!(
            should_consume_contextual_clipboard_pin_paste(true, true, true, 42),
            Some(42)
        );
        // 置顶但未获焦（用户在后台其他软件按 F3）-> 不抢截，走系统剪贴板通用贴图
        assert_eq!(
            should_consume_contextual_clipboard_pin_paste(true, true, false, 42),
            None
        );
        // 隐藏或当前选中非图片 -> 不消费
        assert_eq!(
            should_consume_contextual_clipboard_pin_paste(false, false, true, 42),
            None
        );
        assert_eq!(
            should_consume_contextual_clipboard_pin_paste(true, false, true, 0),
            None
        );
    }
}
