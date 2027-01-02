// ─────────────────────────────────────────────────────────────────────────────
// backup_io.rs — 剪贴板快照按类型过滤导出与幂等合并导入（直连 SQLite 引擎）
// ─────────────────────────────────────────────────────────────────────────────

use crate::blob_store::{resolve_blob_read_path, write_sharded_blob};
use crate::db::{
    adjust_blob_disk_bytes, alloc_next_id_tx, get_meta_u64, insert_or_replace_entry_tx,
    load_all_groups, row_to_full_entry, set_meta_str_tx, ENTRY_FULL_COLUMNS,
};
use crate::model::{
    base64_decode, base64_encode, compute_text_content_hash, detect_color_hex,
    extract_safe_image_ext_from_filename, fnv1a_128_hex, has_path_traversal_or_invalid_blob_name,
    normalize_note, now_epoch_ms, parse_json, push_json_str, sanitize_blob_filename,
    sanitize_group_name, sanitize_image_ext, ClipKind, ClipboardEntry, MAX_GROUPS, MAX_TEXT_BYTES,
};
use crate::storage::blobs_dir;
use crate::store::{truncate_utf8_bytes, StoreInner};
use rusqlite::{params, OptionalExtension};
use std::collections::HashMap;
use std::fs;
use std::path::Path;

impl StoreInner {
    /// 按类型与体积护栏导出剪贴板快照 JSON（严格 MECE 分类：Text/Color/Image/Files 互不串扰）
    #[allow(clippy::too_many_arguments)]
    pub fn export_filtered_json(
        &self,
        include_text: bool,
        include_color: bool,
        include_image: bool,
        include_file: bool,
        max_image_bytes: usize,
        max_total_image_bytes: usize,
        max_items: usize,
    ) -> String {
        let blobs = blobs_dir(&self.data_dir);
        let item_cap = max_items.min(5000);
        let groups = load_all_groups(&self.conn);

        let mut text_count = 0usize;
        let mut color_count = 0usize;
        let mut image_count = 0usize;
        let mut file_count = 0usize;
        let mut skipped_images = 0usize;
        let mut total_exported = 0usize;
        let mut accumulated_image_bytes = 0usize;

        let mut entries_json = String::with_capacity(item_cap.min(256).saturating_mul(256));
        let mut first_entry = true;

        let sql = format!(
            "SELECT {ENTRY_FULL_COLUMNS} FROM entries \
             WHERE deleted_at_ms = 0 \
             ORDER BY pinned DESC, pin_order DESC, updated_ms DESC, id DESC"
        );
        if let Ok(mut stmt) = self.conn.prepare(&sql)
            && let Ok(rows) = stmt.query_map([], row_to_full_entry)
        {
            for entry in rows.flatten() {
                if total_exported >= item_cap {
                    break;
                }
                match entry.kind {
                    ClipKind::Text => {
                        if !include_text {
                            continue;
                        }
                        let html_b64 = read_optional_text_blob_base64(&blobs, &entry.html_rel_path);
                        let rtf_b64 = read_optional_text_blob_base64(&blobs, &entry.rtf_rel_path);
                        if !first_entry {
                            entries_json.push(',');
                        }
                        first_entry = false;
                        append_backup_entry_json(
                            &mut entries_json,
                            &entry,
                            None,
                            None,
                            html_b64.as_deref(),
                            rtf_b64.as_deref(),
                        );
                        text_count += 1;
                        total_exported += 1;
                    }
                    ClipKind::Color => {
                        if !include_color {
                            continue;
                        }
                        if !first_entry {
                            entries_json.push(',');
                        }
                        first_entry = false;
                        append_backup_entry_json(&mut entries_json, &entry, None, None, None, None);
                        color_count += 1;
                        total_exported += 1;
                    }
                    ClipKind::Files => {
                        if !include_file {
                            continue;
                        }
                        if !first_entry {
                            entries_json.push(',');
                        }
                        first_entry = false;
                        append_backup_entry_json(&mut entries_json, &entry, None, None, None, None);
                        file_count += 1;
                        total_exported += 1;
                    }
                    ClipKind::Image => {
                        if !include_image {
                            continue;
                        }
                        let safe_name = sanitize_blob_filename(&entry.image_rel_path);
                        if safe_name.is_empty()
                            || max_image_bytes == 0
                            || max_total_image_bytes == 0
                        {
                            skipped_images += 1;
                            continue;
                        }
                        let blob_path = resolve_blob_read_path(&blobs, &safe_name);
                        let Ok(meta) = fs::metadata(&blob_path) else {
                            skipped_images += 1;
                            continue;
                        };
                        let fsz = meta.len() as usize;
                        if fsz == 0
                            || fsz > max_image_bytes
                            || accumulated_image_bytes.saturating_add(fsz) > max_total_image_bytes
                        {
                            skipped_images += 1;
                            continue;
                        }
                        let Ok(raw_bytes) = fs::read(&blob_path) else {
                            skipped_images += 1;
                            continue;
                        };
                        if raw_bytes.is_empty()
                            || raw_bytes.len() > max_image_bytes
                            || accumulated_image_bytes.saturating_add(raw_bytes.len())
                                > max_total_image_bytes
                        {
                            skipped_images += 1;
                            continue;
                        }
                        let ext = extract_safe_image_ext_from_filename(&safe_name);
                        let b64 = base64_encode(&raw_bytes);
                        accumulated_image_bytes =
                            accumulated_image_bytes.saturating_add(raw_bytes.len());
                        if !first_entry {
                            entries_json.push(',');
                        }
                        first_entry = false;
                        append_backup_entry_json(
                            &mut entries_json,
                            &entry,
                            Some(ext),
                            Some(&b64),
                            None,
                            None,
                        );
                        image_count += 1;
                        total_exported += 1;
                    }
                }
            }
        }

        let mut out = String::with_capacity(entries_json.len() + groups.len() * 80 + 192);
        out.push_str("{\"version\":1,\"groups\":[");
        for (idx, g) in groups.iter().enumerate() {
            if idx > 0 {
                out.push(',');
            }
            out.push_str("{\"id\":");
            push_json_str(&g.id, &mut out);
            out.push_str(",\"name\":");
            push_json_str(&g.name, &mut out);
            out.push_str(",\"createdAt\":");
            out.push_str(&g.created_ms.to_string());
            out.push('}');
        }
        out.push_str("],\"counts\":{\"text\":");
        out.push_str(&text_count.to_string());
        out.push_str(",\"color\":");
        out.push_str(&color_count.to_string());
        out.push_str(",\"image\":");
        out.push_str(&image_count.to_string());
        out.push_str(",\"file\":");
        out.push_str(&file_count.to_string());
        out.push_str(",\"skippedImages\":");
        out.push_str(&skipped_images.to_string());
        out.push_str("},\"entries\":[");
        out.push_str(&entries_json);
        out.push_str("]}");
        out
    }

    /// 按类型过滤并以幂等去重方式合并导入剪贴板快照（自动重建分组映射、严格拦截路径穿越、完成后刷盘）
    pub fn import_filtered_json(
        &mut self,
        payload_json: &str,
        include_text: bool,
        include_color: bool,
        include_image: bool,
        include_file: bool,
    ) -> Result<usize, String> {
        const MAX_IMPORT_IMAGE_BYTES: usize = 16 * 1024 * 1024;
        const MAX_IMPORT_ENTRIES: usize = 5000;

        let root = parse_json(payload_json)?;
        if root.as_object().is_none() {
            return Err("invalid_clipboard_backup_root".to_string());
        }
        let Some(entries_val) = root.get("entries").and_then(|v| v.as_array()) else {
            return Err("missing_clipboard_entries".to_string());
        };

        let mut existing_groups = load_all_groups(&self.conn);
        let mut next_group_id = get_meta_u64(&self.conn, "next_group_id", 1).max(1);
        let mut group_id_map: HashMap<String, String> = HashMap::new();
        let blobs = blobs_dir(&self.data_dir);
        let _ = fs::create_dir_all(&blobs);

        let mut changed = false;
        let mut imported_count = 0usize;
        let mut added_blob_bytes = 0i64;
        let now_fallback = now_epoch_ms();

        let tx = self
            .conn
            .transaction()
            .map_err(|e| format!("begin import tx failed: {}", e))?;

        if let Some(groups_arr) = root.get("groups").and_then(|v| v.as_array()) {
            for g in groups_arr {
                let Some(old_id) = g.get("id").and_then(|v| v.as_str()) else {
                    continue;
                };
                let Some(raw_name) = g.get("name").and_then(|v| v.as_str()) else {
                    continue;
                };
                let old_id_clean = old_id.trim();
                let name = sanitize_group_name(raw_name);
                if old_id_clean.is_empty() || name.is_empty() {
                    continue;
                }
                if let Some(existing) = existing_groups
                    .iter()
                    .find(|cur| cur.name.eq_ignore_ascii_case(&name))
                {
                    group_id_map.insert(old_id_clean.to_string(), existing.id.clone());
                    continue;
                }
                if existing_groups.len() >= MAX_GROUPS {
                    continue;
                }
                let new_gid = format!("grp_{}", next_group_id);
                next_group_id = next_group_id.saturating_add(1);
                let created_ms = g
                    .get("createdAt")
                    .and_then(|v| v.as_u64())
                    .unwrap_or_else(now_epoch_ms);
                tx.execute(
                    "INSERT INTO groups (id, name, created_ms) VALUES (?1, ?2, ?3)",
                    params![new_gid, name, created_ms as i64],
                )
                .map_err(|e| format!("insert group failed: {}", e))?;
                existing_groups.push(crate::model::ClipboardGroup {
                    id: new_gid.clone(),
                    name,
                    created_ms,
                });
                group_id_map.insert(old_id_clean.to_string(), new_gid);
                changed = true;
            }
            set_meta_str_tx(&tx, "next_group_id", &next_group_id.to_string())?;
        }

        let find_dup_sql = format!(
            "SELECT {ENTRY_FULL_COLUMNS} FROM entries \
             WHERE deleted_at_ms = 0 AND kind = ?1 AND content_hash = ?2 \
             LIMIT 1"
        );

        for item in entries_val.iter().take(MAX_IMPORT_ENTRIES) {
            let Some(kind_str) = item.get("kind").and_then(|v| v.as_str()) else {
                continue;
            };
            let Some(kind) = ClipKind::from_str_loose(kind_str) else {
                continue;
            };
            let allowed = match kind {
                ClipKind::Text => include_text,
                ClipKind::Color => include_color,
                ClipKind::Image => include_image,
                ClipKind::Files => include_file,
            };
            if !allowed {
                continue;
            }

            let raw_group_id = item
                .get("groupId")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .trim();
            let resolved_group_id = if raw_group_id.is_empty() {
                String::new()
            } else if let Some(mapped) = group_id_map.get(raw_group_id) {
                mapped.clone()
            } else if existing_groups.iter().any(|g| g.id == raw_group_id) {
                raw_group_id.to_string()
            } else {
                String::new()
            };

            let pinned = item.get("pinned").and_then(|v| v.as_bool()).unwrap_or(false);
            let pin_order = if pinned {
                item.get("pinOrder").and_then(|v| v.as_i64()).unwrap_or(0)
            } else {
                0
            };
            let copy_count = item
                .get("copyCount")
                .and_then(|v| v.as_u64())
                .unwrap_or(1)
                .clamp(1, u32::MAX as u64) as u32;
            let source_app = item
                .get("sourceApp")
                .and_then(|v| v.as_str())
                .unwrap_or("")
                .to_string();
            let created_ms = item
                .get("createdAt")
                .and_then(|v| v.as_u64())
                .filter(|&v| v > 0)
                .unwrap_or(now_fallback);
            let updated_ms = item
                .get("updatedAt")
                .and_then(|v| v.as_u64())
                .filter(|&v| v > 0)
                .unwrap_or(created_ms);
            let note = normalize_note(item.get("note").and_then(|v| v.as_str()).unwrap_or(""));

            match kind {
                ClipKind::Image => {
                    if let Some(raw_img_file) = item.get("imageFile").and_then(|v| v.as_str())
                        && has_path_traversal_or_invalid_blob_name(raw_img_file)
                    {
                        continue;
                    }
                    let raw_ext = item
                        .get("imageExt")
                        .and_then(|v| v.as_str())
                        .unwrap_or("png");
                    let Some(safe_ext) = sanitize_image_ext(raw_ext) else {
                        continue;
                    };
                    let Some(img_b64) = item.get("imageBase64").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let Ok(img_bytes) = base64_decode(img_b64, MAX_IMPORT_IMAGE_BYTES) else {
                        continue;
                    };
                    if img_bytes.is_empty() {
                        continue;
                    }

                    let blob_hash = fnv1a_128_hex(&img_bytes);
                    let raw_hash = item
                        .get("contentHash")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .trim()
                        .to_ascii_lowercase();
                    let content_hash = if !raw_hash.is_empty() && raw_hash.len() <= 128 {
                        raw_hash
                    } else {
                        blob_hash.clone()
                    };

                    let image_width = item
                        .get("imageWidth")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0)
                        .min(u32::MAX as u64) as u32;
                    let image_height = item
                        .get("imageHeight")
                        .and_then(|v| v.as_u64())
                        .unwrap_or(0)
                        .min(u32::MAX as u64) as u32;

                    let existing_opt = tx
                        .query_row(
                            &find_dup_sql,
                            params![kind as u8 as i64, content_hash],
                            row_to_full_entry,
                        )
                        .optional()
                        .ok()
                        .flatten();

                    if let Some(mut existing) = existing_opt {
                        let mut entry_dirty = false;
                        if pinned && !existing.pinned {
                            existing.pinned = true;
                            existing.pin_order = existing.pin_order.max(pin_order);
                            entry_dirty = true;
                        }
                        if existing.group_id.is_empty() && !resolved_group_id.is_empty() {
                            existing.group_id = resolved_group_id;
                            entry_dirty = true;
                        }
                        if created_ms < existing.created_ms || existing.created_ms == 0 {
                            existing.created_ms = created_ms;
                            entry_dirty = true;
                        }
                        if updated_ms > existing.updated_ms {
                            existing.updated_ms = updated_ms;
                            entry_dirty = true;
                        }
                        if !existing.image_rel_path.is_empty() {
                            let safe_existing = sanitize_blob_filename(&existing.image_rel_path);
                            if !safe_existing.is_empty()
                                && !resolve_blob_read_path(&blobs, &safe_existing).is_file()
                                && write_sharded_blob(&blobs, &safe_existing, &img_bytes).is_ok()
                            {
                                added_blob_bytes += img_bytes.len() as i64;
                            }
                        }
                        if entry_dirty {
                            existing.rebuild_derived_fields();
                            insert_or_replace_entry_tx(&tx, &existing)?;
                            changed = true;
                        }
                        continue;
                    }

                    let safe_file = format!("img_imp_{}.{}", &blob_hash[..16], safe_ext);
                    if write_sharded_blob(&blobs, &safe_file, &img_bytes).is_err() {
                        continue;
                    }
                    added_blob_bytes += img_bytes.len() as i64;

                    let mut text = item
                        .get("text")
                        .and_then(|v| v.as_str())
                        .unwrap_or("")
                        .to_string();
                    if text.is_empty() {
                        text = format!("Image {}x{}", image_width, image_height);
                    }
                    let id = alloc_next_id_tx(&tx)?;
                    let mut entry = ClipboardEntry {
                        id,
                        kind: ClipKind::Image,
                        text,
                        preview: String::new(),
                        image_rel_path: safe_file,
                        image_width,
                        image_height,
                        content_hash,
                        source_app,
                        color_hex: String::new(),
                        byte_size: img_bytes.len() as u64,
                        created_ms,
                        updated_ms,
                        pinned,
                        pin_order,
                        copy_count,
                        group_id: resolved_group_id,
                        html_rel_path: String::new(),
                        rtf_rel_path: String::new(),
                        note,
                        deleted_at_ms: 0,
                        source_group_key: String::new(),
                        search_blob_lower: String::new(),
                    };
                    entry.rebuild_derived_fields();
                    insert_or_replace_entry_tx(&tx, &entry)?;
                    imported_count += 1;
                    changed = true;
                }
                ClipKind::Text | ClipKind::Color | ClipKind::Files => {
                    let Some(raw_text) = item.get("text").and_then(|v| v.as_str()) else {
                        continue;
                    };
                    let text = if raw_text.len() > MAX_TEXT_BYTES {
                        truncate_utf8_bytes(raw_text, MAX_TEXT_BYTES)
                    } else {
                        raw_text.to_string()
                    };
                    if text.trim().is_empty() {
                        continue;
                    }
                    let color_hex = if kind == ClipKind::Color {
                        let raw_hex = item
                            .get("colorHex")
                            .and_then(|v| v.as_str())
                            .unwrap_or("")
                            .trim();
                        if !raw_hex.is_empty() {
                            detect_color_hex(raw_hex).unwrap_or_else(|| raw_hex.to_string())
                        } else {
                            detect_color_hex(&text).unwrap_or_else(|| text.trim().to_string())
                        }
                    } else {
                        String::new()
                    };

                    let content_hash = compute_text_content_hash(kind, &text);
                    let existing_opt = tx
                        .query_row(
                            &find_dup_sql,
                            params![kind as u8 as i64, content_hash],
                            row_to_full_entry,
                        )
                        .optional()
                        .ok()
                        .flatten();

                    if let Some(mut existing) = existing_opt {
                        let mut entry_dirty = false;
                        if pinned && !existing.pinned {
                            existing.pinned = true;
                            existing.pin_order = existing.pin_order.max(pin_order);
                            entry_dirty = true;
                        }
                        if existing.group_id.is_empty() && !resolved_group_id.is_empty() {
                            existing.group_id = resolved_group_id;
                            entry_dirty = true;
                        }
                        if created_ms < existing.created_ms || existing.created_ms == 0 {
                            existing.created_ms = created_ms;
                            entry_dirty = true;
                        }
                        if updated_ms > existing.updated_ms {
                            existing.updated_ms = updated_ms;
                            entry_dirty = true;
                        }
                        if existing.source_app.is_empty() && !source_app.is_empty() {
                            existing.source_app = source_app;
                            entry_dirty = true;
                        }
                        if entry_dirty {
                            existing.rebuild_derived_fields();
                            insert_or_replace_entry_tx(&tx, &existing)?;
                            changed = true;
                        }
                        continue;
                    }

                    let mut html_rel_path = String::new();
                    let mut rtf_rel_path = String::new();
                    if kind == ClipKind::Text {
                        if let Some(html_b64) = item.get("htmlBase64").and_then(|v| v.as_str())
                            && let Ok(bytes) = base64_decode(html_b64, MAX_TEXT_BYTES)
                            && !bytes.is_empty()
                        {
                            let h = fnv1a_128_hex(&bytes);
                            let fname = format!("h_imp_{}.html", &h[..16]);
                            if write_sharded_blob(&blobs, &fname, &bytes).is_ok() {
                                added_blob_bytes += bytes.len() as i64;
                                html_rel_path = fname;
                            }
                        }
                        if let Some(rtf_b64) = item.get("rtfBase64").and_then(|v| v.as_str())
                            && let Ok(bytes) = base64_decode(rtf_b64, MAX_TEXT_BYTES)
                            && !bytes.is_empty()
                        {
                            let h = fnv1a_128_hex(&bytes);
                            let fname = format!("r_imp_{}.rtf", &h[..16]);
                            if write_sharded_blob(&blobs, &fname, &bytes).is_ok() {
                                added_blob_bytes += bytes.len() as i64;
                                rtf_rel_path = fname;
                            }
                        }
                    }

                    let byte_size = text.len() as u64;
                    let id = alloc_next_id_tx(&tx)?;
                    let mut entry = ClipboardEntry {
                        id,
                        kind,
                        text,
                        preview: String::new(),
                        image_rel_path: String::new(),
                        image_width: 0,
                        image_height: 0,
                        content_hash,
                        source_app,
                        color_hex,
                        byte_size,
                        created_ms,
                        updated_ms,
                        pinned,
                        pin_order,
                        copy_count,
                        group_id: resolved_group_id,
                        html_rel_path,
                        rtf_rel_path,
                        note,
                        deleted_at_ms: 0,
                        source_group_key: String::new(),
                        search_blob_lower: String::new(),
                    };
                    entry.rebuild_derived_fields();
                    insert_or_replace_entry_tx(&tx, &entry)?;
                    imported_count += 1;
                    changed = true;
                }
            }
        }

        tx.commit()
            .map_err(|e| format!("commit import tx failed: {}", e))?;

        if added_blob_bytes > 0 {
            adjust_blob_disk_bytes(&self.conn, added_blob_bytes);
        }
        if changed {
            self.pending_durable_sync = true;
            self.flush_durable();
        }
        Ok(imported_count)
    }
}

fn read_optional_text_blob_base64(blobs_root: &Path, rel_name: &str) -> Option<String> {
    let safe = sanitize_blob_filename(rel_name);
    if safe.is_empty() {
        return None;
    }
    let path = resolve_blob_read_path(blobs_root, &safe);
    let meta = fs::metadata(&path).ok()?;
    if meta.len() == 0 || meta.len() as usize > MAX_TEXT_BYTES {
        return None;
    }
    let bytes = fs::read(&path).ok()?;
    if bytes.is_empty() || bytes.len() > MAX_TEXT_BYTES {
        return None;
    }
    Some(base64_encode(&bytes))
}

fn append_backup_entry_json(
    out: &mut String,
    entry: &ClipboardEntry,
    image_ext: Option<&str>,
    image_b64: Option<&str>,
    html_b64: Option<&str>,
    rtf_b64: Option<&str>,
) {
    out.push_str("{\"kind\":");
    push_json_str(entry.kind.as_str(), out);
    out.push_str(",\"text\":");
    push_json_str(&entry.text, out);
    out.push_str(",\"colorHex\":");
    push_json_str(&entry.color_hex, out);
    out.push_str(",\"sourceApp\":");
    push_json_str(&entry.source_app, out);
    out.push_str(",\"contentHash\":");
    push_json_str(&entry.content_hash, out);
    out.push_str(",\"byteSize\":");
    out.push_str(&entry.byte_size.to_string());
    out.push_str(",\"createdAt\":");
    out.push_str(&entry.created_ms.to_string());
    out.push_str(",\"updatedAt\":");
    out.push_str(&entry.updated_ms.to_string());
    out.push_str(",\"pinned\":");
    out.push_str(if entry.pinned { "true" } else { "false" });
    out.push_str(",\"pinOrder\":");
    out.push_str(&entry.pin_order.to_string());
    out.push_str(",\"copyCount\":");
    out.push_str(&entry.copy_count.to_string());
    out.push_str(",\"groupId\":");
    push_json_str(&entry.group_id, out);
    if let (Some(ext), Some(b64)) = (image_ext, image_b64) {
        out.push_str(",\"imageWidth\":");
        out.push_str(&entry.image_width.to_string());
        out.push_str(",\"imageHeight\":");
        out.push_str(&entry.image_height.to_string());
        out.push_str(",\"imageExt\":");
        push_json_str(ext, out);
        out.push_str(",\"imageBase64\":");
        push_json_str(b64, out);
    }
    if let Some(hb) = html_b64 {
        out.push_str(",\"htmlBase64\":");
        push_json_str(hb, out);
    }
    if let Some(rb) = rtf_b64 {
        out.push_str(",\"rtfBase64\":");
        push_json_str(rb, out);
    }
    out.push('}');
}
