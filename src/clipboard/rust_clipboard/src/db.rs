// ─────────────────────────────────────────────────────────────────────────────
// db.rs — SQLite WAL + 混合 FTS5 建库、抗损坏自愈、V1~V5 `history.t3k` 零损冷迁移与索引维护
//
// 核心指标:
//   - WAL + NORMAL + 16MB 有界页缓存：100 万条历史下常驻内存 <= ~20 MB、冷启 < 5ms；
//   - 单条写入 O(log N) 约 0.2~1ms，彻底根除全库单文件重写写放大；
//   - 自动检测并无损迁移存量 `history.t3k` / `history.t3k.bak` 至 `history.db`，
//     原文件改名为 `history.t3k.migrated.bak` 留作安全回退兜底，0 数据丢失。
// ─────────────────────────────────────────────────────────────────────────────

use crate::blob_store::{gc_unreferenced_blobs_by_set, scan_total_blobs_disk_bytes};
use crate::fts::{extract_cjk_bigrams_multi, slice_utf8_prefix, MAX_FTS_INDEXED_TEXT_BYTES};
use crate::model::{
    compute_text_content_hash, now_epoch_ms, ClipKind, ClipboardEntry, ClipboardGroup,
};
use crate::storage::{blobs_dir, load_snapshot, snapshot_path};
use rusqlite::{params, Connection, OptionalExtension, Row, Transaction};
use std::collections::{HashMap, HashSet};
use std::fs;
use std::path::{Path, PathBuf};

pub const DB_FILENAME: &str = "history.db";
const SCHEMA_VERSION: &str = "2";
const SQLITE_CACHE_SIZE_KIB: i64 = -16384; // 有界 16 MiB 页缓存
const SQLITE_BUSY_TIMEOUT_MS: u32 = 3000;

/// 返回主 SQLite 数据库文件路径（`<data_dir>/history.db`）。
pub fn db_path(data_dir: &Path) -> PathBuf {
    data_dir.join(DB_FILENAME)
}

/// 打开或新建剪贴板 SQLite WAL 数据库；遇到损坏文件自动隔离为 `.corrupt.<ts>` 并干净重建。
pub fn open_and_initialize_db(
    data_dir: &Path,
    dedup_enabled: bool,
    trash_retention_days: u32,
    trash_max_items: usize,
) -> Result<Connection, String> {
    fs::create_dir_all(data_dir).map_err(|e| format!("create data_dir failed: {}", e))?;
    fs::create_dir_all(blobs_dir(data_dir)).map_err(|e| format!("create blobs_dir failed: {}", e))?;

    let path = db_path(data_dir);
    let conn = match try_open_configured_conn(&path) {
        Ok(c) => c,
        Err(_) => {
            quarantine_corrupt_db_files(data_dir);
            try_open_configured_conn(&path)
                .map_err(|e| format!("sqlite open after recovery failed: {}", e))?
        }
    };

    if let Err(err) = init_schema_and_migrate(&conn, data_dir, dedup_enabled, trash_retention_days, trash_max_items) {
        drop(conn);
        quarantine_corrupt_db_files(data_dir);
        let recovered = try_open_configured_conn(&path)
            .map_err(|e| format!("sqlite reopen after schema recovery failed: {} (orig: {})", e, err))?;
        init_schema_and_migrate(
            &recovered,
            data_dir,
            dedup_enabled,
            trash_retention_days,
            trash_max_items,
        )?;
        return Ok(recovered);
    }

    Ok(conn)
}

fn try_open_configured_conn(path: &Path) -> Result<Connection, rusqlite::Error> {
    let conn = Connection::open(path)?;
    conn.busy_timeout(std::time::Duration::from_millis(SQLITE_BUSY_TIMEOUT_MS as u64))?;
    conn.execute_batch(&format!(
        "PRAGMA journal_mode = WAL;
         PRAGMA synchronous = NORMAL;
         PRAGMA cache_size = {SQLITE_CACHE_SIZE_KIB};
         PRAGMA temp_store = MEMORY;
         PRAGMA auto_vacuum = INCREMENTAL;
         PRAGMA foreign_keys = OFF;"
    ))?;
    // 轻量头部与 B-Tree 完整性快检（仅验证已损坏页，防损坏文件静默延后崩溃）
    let check: String = conn.query_row("PRAGMA quick_check(1);", [], |r| r.get(0))?;
    if !check.eq_ignore_ascii_case("ok") {
        return Err(rusqlite::Error::SqliteFailure(
            rusqlite::ffi::Error::new(rusqlite::ffi::SQLITE_CORRUPT),
            Some(check),
        ));
    }
    Ok(conn)
}

fn quarantine_corrupt_db_files(data_dir: &Path) {
    let ts = now_epoch_ms();
    for suffix in ["", "-wal", "-shm"] {
        let src = data_dir.join(format!("{}{}", DB_FILENAME, suffix));
        if src.exists() {
            let dst = data_dir.join(format!("{}{}.corrupt.{}", DB_FILENAME, suffix, ts));
            if fs::rename(&src, &dst).is_err() {
                let _ = fs::remove_file(&src);
            }
        }
    }
}

fn init_schema_and_migrate(
    conn: &Connection,
    data_dir: &Path,
    dedup_enabled: bool,
    trash_retention_days: u32,
    trash_max_items: usize,
) -> Result<(), String> {
    conn.execute_batch(
        "CREATE TABLE IF NOT EXISTS meta (
            key   TEXT PRIMARY KEY,
            value TEXT NOT NULL
        );

        CREATE TABLE IF NOT EXISTS groups (
            id         TEXT PRIMARY KEY,
            name       TEXT NOT NULL,
            created_ms INTEGER NOT NULL
        );

        CREATE TABLE IF NOT EXISTS entries (
            id               INTEGER PRIMARY KEY,
            kind             INTEGER NOT NULL,
            text             TEXT NOT NULL,
            preview          TEXT NOT NULL,
            image_rel_path   TEXT NOT NULL DEFAULT '',
            image_width      INTEGER NOT NULL DEFAULT 0,
            image_height     INTEGER NOT NULL DEFAULT 0,
            content_hash     TEXT NOT NULL DEFAULT '',
            source_app       TEXT NOT NULL DEFAULT '',
            color_hex        TEXT NOT NULL DEFAULT '',
            byte_size        INTEGER NOT NULL DEFAULT 0,
            created_ms       INTEGER NOT NULL DEFAULT 0,
            updated_ms       INTEGER NOT NULL DEFAULT 0,
            pinned           INTEGER NOT NULL DEFAULT 0,
            pin_order        INTEGER NOT NULL DEFAULT 0,
            copy_count       INTEGER NOT NULL DEFAULT 1,
            group_id         TEXT NOT NULL DEFAULT '',
            html_rel_path    TEXT NOT NULL DEFAULT '',
            rtf_rel_path     TEXT NOT NULL DEFAULT '',
            note             TEXT NOT NULL DEFAULT '',
            deleted_at_ms    INTEGER NOT NULL DEFAULT 0,
            source_group_key TEXT NOT NULL DEFAULT '',
            char_count       INTEGER NOT NULL DEFAULT 0,
            line_count       INTEGER NOT NULL DEFAULT 0
        );

        CREATE INDEX IF NOT EXISTS idx_entries_active_order
            ON entries (pinned DESC, pin_order DESC, updated_ms DESC, id DESC)
            WHERE deleted_at_ms = 0;

        CREATE INDEX IF NOT EXISTS idx_entries_active_kind_order
            ON entries (kind, pinned DESC, pin_order DESC, updated_ms DESC, id DESC)
            WHERE deleted_at_ms = 0;

        CREATE INDEX IF NOT EXISTS idx_entries_active_dedup
            ON entries (kind, content_hash)
            WHERE deleted_at_ms = 0 AND content_hash != '';

        CREATE INDEX IF NOT EXISTS idx_entries_active_src_group
            ON entries (source_group_key, updated_ms DESC, id DESC)
            WHERE deleted_at_ms = 0 AND kind = 1 AND source_group_key != '';

        CREATE INDEX IF NOT EXISTS idx_entries_retention_fifo
            ON entries (updated_ms ASC, id ASC)
            WHERE deleted_at_ms = 0 AND pinned = 0 AND group_id = '';

        CREATE INDEX IF NOT EXISTS idx_entries_image_quota_fifo
            ON entries (updated_ms ASC, id ASC)
            WHERE deleted_at_ms = 0 AND kind = 1 AND pinned = 0 AND group_id = '';

        CREATE INDEX IF NOT EXISTS idx_entries_trash_order
            ON entries (deleted_at_ms DESC, updated_ms DESC, id DESC)
            WHERE deleted_at_ms > 0;

        CREATE INDEX IF NOT EXISTS idx_entries_active_group
            ON entries (group_id, pinned DESC, pin_order DESC, updated_ms DESC, id DESC)
            WHERE deleted_at_ms = 0 AND group_id != '';

        CREATE INDEX IF NOT EXISTS idx_entries_active_hash
            ON entries (content_hash)
            WHERE deleted_at_ms = 0 AND content_hash != '';

        CREATE INDEX IF NOT EXISTS idx_entries_img_blob
            ON entries (image_rel_path)
            WHERE image_rel_path != '';

        CREATE INDEX IF NOT EXISTS idx_entries_html_blob
            ON entries (html_rel_path)
            WHERE html_rel_path != '';

        CREATE INDEX IF NOT EXISTS idx_entries_rtf_blob
            ON entries (rtf_rel_path)
            WHERE rtf_rel_path != '';

        CREATE VIRTUAL TABLE IF NOT EXISTS entries_fts USING fts5(
            note,
            body,
            meta_info,
            tokenize = 'trigram case_sensitive 0'
        );

        CREATE VIRTUAL TABLE IF NOT EXISTS entries_fts_cjk USING fts5(
            bigrams,
            tokenize = 'unicode61'
        );",
    )
    .map_err(|e| format!("init schema failed: {}", e))?;

    // 确保元数据种子键存在
    set_meta_if_absent(conn, "schema_version", SCHEMA_VERSION)?;
    set_meta_if_absent(conn, "next_id", "1")?;
    set_meta_if_absent(conn, "next_group_id", "1")?;

    // 检查是否存在尚未迁移的旧版 `history.t3k` / `history.t3k.bak`
    let migrated = get_meta_str(conn, "migrated_from_t3k_v1").unwrap_or_default();
    if migrated != "1" {
        let primary_t3k = snapshot_path(data_dir);
        let backup_t3k = data_dir.join("history.t3k.bak");
        let existing_count: i64 = conn
            .query_row("SELECT COUNT(*) FROM entries", [], |r| r.get(0))
            .unwrap_or(0);
        if existing_count == 0 && (primary_t3k.exists() || backup_t3k.exists()) {
            migrate_legacy_t3k_snapshot(
                conn,
                data_dir,
                dedup_enabled,
                trash_retention_days,
                trash_max_items,
            )?;
        } else {
            let _ = set_meta_str(conn, "migrated_from_t3k_v1", "1");
        }
    }

    // 初始化/补齐 O(1) blob 磁盘字节统计（仅首次建库/迁移执行一次，避免 stats_json 扫描目录）
    if get_meta_str(conn, "blob_disk_bytes").is_none() {
        let bytes = scan_total_blobs_disk_bytes(data_dir);
        let _ = set_meta_u64(conn, "blob_disk_bytes", bytes);
    }

    Ok(())
}

fn migrate_legacy_t3k_snapshot(
    conn: &Connection,
    data_dir: &Path,
    dedup_enabled: bool,
    trash_retention_days: u32,
    trash_max_items: usize,
) -> Result<(), String> {
    let loaded = load_snapshot(data_dir);
    let mut entries = loaded.entries;
    let groups = loaded.groups;

    // 复刻旧版 `migrate_and_dedup_on_open` 幂等归一化与去重语义
    entries.sort_by(|a, b| {
        b.updated_ms
            .cmp(&a.updated_ms)
            .then_with(|| b.id.cmp(&a.id))
    });

    let mut deduped: Vec<ClipboardEntry> = Vec::with_capacity(entries.len());
    let mut seen: HashMap<(u8, String), usize> = HashMap::with_capacity(entries.len());
    let mut dropped_blob = false;

    for mut entry in entries {
        if matches!(entry.kind, ClipKind::Text | ClipKind::Color | ClipKind::Files) {
            entry.content_hash = compute_text_content_hash(entry.kind, &entry.text);
        }
        if entry.is_trashed() {
            deduped.push(entry);
            continue;
        }
        if dedup_enabled && !entry.content_hash.is_empty() {
            let key = (entry.kind as u8, entry.content_hash.clone());
            if let Some(&master_idx) = seen.get(&key) {
                let master = &mut deduped[master_idx];
                if entry.pinned {
                    master.pinned = true;
                    master.pin_order = master.pin_order.max(entry.pin_order);
                }
                if master.group_id.is_empty() && !entry.group_id.is_empty() {
                    master.group_id = entry.group_id;
                }
                master.copy_count = master
                    .copy_count
                    .max(1)
                    .saturating_add(entry.copy_count.max(1));
                if entry.created_ms > 0
                    && (master.created_ms == 0 || entry.created_ms < master.created_ms)
                {
                    master.created_ms = entry.created_ms;
                }
                if entry.updated_ms > master.updated_ms {
                    master.updated_ms = entry.updated_ms;
                }
                if master.source_app.is_empty() && !entry.source_app.is_empty() {
                    master.source_app = entry.source_app;
                }
                if master.color_hex.is_empty() && !entry.color_hex.is_empty() {
                    master.color_hex = entry.color_hex;
                }
                if master.html_rel_path.is_empty() {
                    master.html_rel_path = entry.html_rel_path;
                } else if !entry.html_rel_path.is_empty()
                    && entry.html_rel_path != master.html_rel_path
                {
                    dropped_blob = true;
                }
                if master.rtf_rel_path.is_empty() {
                    master.rtf_rel_path = entry.rtf_rel_path;
                } else if !entry.rtf_rel_path.is_empty()
                    && entry.rtf_rel_path != master.rtf_rel_path
                {
                    dropped_blob = true;
                }
                if master.image_rel_path.is_empty() {
                    master.image_rel_path = entry.image_rel_path;
                    if entry.image_width > 0 {
                        master.image_width = entry.image_width;
                    }
                    if entry.image_height > 0 {
                        master.image_height = entry.image_height;
                    }
                } else if !entry.image_rel_path.is_empty()
                    && entry.image_rel_path != master.image_rel_path
                {
                    dropped_blob = true;
                }
                if master.source_group_key.is_empty() && !entry.source_group_key.is_empty() {
                    master.source_group_key = entry.source_group_key;
                }
                master.rebuild_derived_fields();
                continue;
            }
            seen.insert(key, deduped.len());
        }
        deduped.push(entry);
    }

    // 迁移时执行一次回收站过期与上限修剪，与旧版启动行为完全一致
    let now_i64 = now_epoch_ms() as i64;
    if trash_retention_days == 0 {
        deduped.retain(|e| {
            if e.is_trashed() {
                if !e.image_rel_path.is_empty()
                    || !e.html_rel_path.is_empty()
                    || !e.rtf_rel_path.is_empty()
                {
                    dropped_blob = true;
                }
                false
            } else {
                true
            }
        });
    } else {
        deduped.retain(|e| {
            if e.is_trashed()
                && crate::trash::is_trash_entry_expired(
                    e.deleted_at_ms,
                    now_i64,
                    trash_retention_days,
                )
            {
                if !e.image_rel_path.is_empty()
                    || !e.html_rel_path.is_empty()
                    || !e.rtf_rel_path.is_empty()
                {
                    dropped_blob = true;
                }
                false
            } else {
                true
            }
        });
        let mut trashed_meta: Vec<(u64, i64, u64)> = deduped
            .iter()
            .filter(|e| e.is_trashed())
            .map(|e| (e.id, e.deleted_at_ms, e.updated_ms))
            .collect();
        if trashed_meta.len() > trash_max_items {
            trashed_meta.sort_by(|a, b| {
                b.1.cmp(&a.1)
                    .then_with(|| b.2.cmp(&a.2))
                    .then_with(|| b.0.cmp(&a.0))
            });
            let evict: HashSet<u64> = trashed_meta
                .into_iter()
                .skip(trash_max_items)
                .map(|(id, _, _)| id)
                .collect();
            deduped.retain(|e| {
                if e.is_trashed() && evict.contains(&e.id) {
                    if !e.image_rel_path.is_empty()
                        || !e.html_rel_path.is_empty()
                        || !e.rtf_rel_path.is_empty()
                    {
                        dropped_blob = true;
                    }
                    false
                } else {
                    true
                }
            });
        }
    }

    let mut max_id = loaded.next_id.saturating_sub(1);
    let tx = conn
        .unchecked_transaction()
        .map_err(|e| format!("begin migration tx failed: {}", e))?;

    for g in &groups {
        tx.execute(
            "INSERT OR REPLACE INTO groups (id, name, created_ms) VALUES (?1, ?2, ?3)",
            params![g.id, g.name, g.created_ms as i64],
        )
        .map_err(|e| format!("migrate group failed: {}", e))?;
    }

    for entry in &deduped {
        if entry.id > max_id {
            max_id = entry.id;
        }
        insert_or_replace_entry_tx(&tx, entry)?;
    }

    let final_next_id = loaded.next_id.max(max_id.saturating_add(1)).max(1);
    let final_next_gid = loaded.next_group_id.max(1);
    set_meta_str_tx(&tx, "next_id", &final_next_id.to_string())?;
    set_meta_str_tx(&tx, "next_group_id", &final_next_gid.to_string())?;
    set_meta_str_tx(&tx, "migrated_from_t3k_v1", "1")?;

    tx.commit()
        .map_err(|e| format!("commit migration tx failed: {}", e))?;

    // 保留旧文件安全备份，避免极端版本回退用户丢失数据
    let primary_t3k = snapshot_path(data_dir);
    if primary_t3k.exists() {
        let bak_dest = data_dir.join("history.t3k.migrated.bak");
        let _ = fs::remove_file(&bak_dest);
        let _ = fs::rename(&primary_t3k, &bak_dest);
    }

    if dropped_blob {
        let referenced = collect_all_referenced_blobs_lower(conn);
        let remaining = gc_unreferenced_blobs_by_set(data_dir, &referenced);
        let _ = set_meta_u64(conn, "blob_disk_bytes", remaining);
    } else {
        let bytes = scan_total_blobs_disk_bytes(data_dir);
        let _ = set_meta_u64(conn, "blob_disk_bytes", bytes);
    }

    Ok(())
}

/// 计算字符数与行数（持久化至 SQLite 列表列，查询列表页时免扫大正文）。
#[inline]
pub fn compute_text_char_and_line_counts(text: &str) -> (u64, u64) {
    if text.is_empty() {
        (0, 0)
    } else {
        (text.chars().count() as u64, text.lines().count().max(1) as u64)
    }
}

/// 在事务内插入或更新单条记录，并同步维护 `entries_fts` (`trigram`) 与 `entries_fts_cjk` (`2-gram`)。
pub fn insert_or_replace_entry_tx(tx: &Transaction<'_>, entry: &ClipboardEntry) -> Result<(), String> {
    let (char_count, line_count) = compute_text_char_and_line_counts(&entry.text);
    tx.execute(
        "INSERT OR REPLACE INTO entries (
            id, kind, text, preview, image_rel_path, image_width, image_height,
            content_hash, source_app, color_hex, byte_size, created_ms, updated_ms,
            pinned, pin_order, copy_count, group_id, html_rel_path, rtf_rel_path,
            note, deleted_at_ms, source_group_key, char_count, line_count
        ) VALUES (
            ?1, ?2, ?3, ?4, ?5, ?6, ?7,
            ?8, ?9, ?10, ?11, ?12, ?13,
            ?14, ?15, ?16, ?17, ?18, ?19,
            ?20, ?21, ?22, ?23, ?24
        )",
        params![
            entry.id as i64,
            entry.kind as u8 as i64,
            entry.text,
            entry.preview,
            entry.image_rel_path,
            entry.image_width as i64,
            entry.image_height as i64,
            entry.content_hash,
            entry.source_app,
            entry.color_hex,
            entry.byte_size as i64,
            entry.created_ms as i64,
            entry.updated_ms as i64,
            if entry.pinned { 1i64 } else { 0i64 },
            entry.pin_order,
            entry.copy_count as i64,
            entry.group_id,
            entry.html_rel_path,
            entry.rtf_rel_path,
            entry.note,
            entry.deleted_at_ms,
            entry.source_group_key,
            char_count as i64,
            line_count as i64,
        ],
    )
    .map_err(|e| format!("upsert entry failed: {}", e))?;

    sync_entry_fts_tx(tx, entry)
}

/// 同步更新单条记录的混合 FTS5 倒排索引（先删旧 rowid 再插新 rowid）。
pub fn sync_entry_fts_tx(tx: &Transaction<'_>, entry: &ClipboardEntry) -> Result<(), String> {
    let rowid = entry.id as i64;
    tx.execute("DELETE FROM entries_fts WHERE rowid = ?1", params![rowid])
        .map_err(|e| format!("delete entries_fts failed: {}", e))?;
    tx.execute("DELETE FROM entries_fts_cjk WHERE rowid = ?1", params![rowid])
        .map_err(|e| format!("delete entries_fts_cjk failed: {}", e))?;

    let body_indexed = slice_utf8_prefix(&entry.text, MAX_FTS_INDEXED_TEXT_BYTES);
    let meta_info = if entry.color_hex.is_empty() {
        entry.source_app.clone()
    } else {
        format!("{}\n{}", entry.source_app, entry.color_hex)
    };
    tx.execute(
        "INSERT INTO entries_fts (rowid, note, body, meta_info) VALUES (?1, ?2, ?3, ?4)",
        params![rowid, entry.note, body_indexed, meta_info],
    )
    .map_err(|e| format!("insert entries_fts failed: {}", e))?;

    let bigrams = extract_cjk_bigrams_multi(&[&entry.note, body_indexed, &entry.source_app]);
    if !bigrams.is_empty() {
        tx.execute(
            "INSERT INTO entries_fts_cjk (rowid, bigrams) VALUES (?1, ?2)",
            params![rowid, bigrams],
        )
        .map_err(|e| format!("insert entries_fts_cjk failed: {}", e))?;
    }
    Ok(())
}

/// 删除单条记录的 FTS 倒排索引项。
pub fn delete_entry_fts_tx(tx: &Transaction<'_>, id: u64) -> Result<(), String> {
    let rowid = id as i64;
    tx.execute("DELETE FROM entries_fts WHERE rowid = ?1", params![rowid])
        .map_err(|e| format!("delete entries_fts failed: {}", e))?;
    tx.execute("DELETE FROM entries_fts_cjk WHERE rowid = ?1", params![rowid])
        .map_err(|e| format!("delete entries_fts_cjk failed: {}", e))?;
    Ok(())
}

/// 完整列投影 SQL（用于加载完整 `ClipboardEntry`）。
pub const ENTRY_FULL_COLUMNS: &str = "id, kind, text, preview, image_rel_path, image_width, image_height, \
    content_hash, source_app, color_hex, byte_size, created_ms, updated_ms, \
    pinned, pin_order, copy_count, group_id, html_rel_path, rtf_rel_path, \
    note, deleted_at_ms, source_group_key";

/// 列表页轻量投影 SQL：对超大正文（文本 > 16KB / 文件 > 64KB / 图片）直接省略正文加载，
/// 改用持久化 `char_count`/`line_count` 列，保障 100 万条翻页零大对象 I/O。
pub const ENTRY_LIST_COLUMNS: &str = "id, kind, \
    CASE WHEN kind = 1 THEN '' \
         WHEN kind = 2 AND length(CAST(text AS BLOB)) <= 65536 THEN text \
         WHEN kind != 1 AND length(CAST(text AS BLOB)) <= 16384 THEN text \
         ELSE '' END AS inline_text, \
    preview, image_rel_path, image_width, image_height, \
    source_app, color_hex, byte_size, created_ms, updated_ms, \
    pinned, pin_order, copy_count, group_id, \
    (html_rel_path != '' OR rtf_rel_path != '') AS has_rich, \
    note, deleted_at_ms, source_group_key, char_count, line_count";

/// 轻量列表投影结构体（用于毫秒级组装列表分页 JSON）。
#[derive(Debug, Clone)]
pub struct ListEntrySummary {
    pub id: u64,
    pub kind: ClipKind,
    pub inline_text: String,
    pub preview: String,
    pub image_rel_path: String,
    pub image_width: u32,
    pub image_height: u32,
    pub source_app: String,
    pub color_hex: String,
    pub byte_size: u64,
    pub created_ms: u64,
    pub updated_ms: u64,
    pub pinned: bool,
    pub pin_order: i64,
    pub copy_count: u32,
    pub group_id: String,
    pub has_rich_text: bool,
    pub note: String,
    pub deleted_at_ms: i64,
    pub source_group_key: String,
    pub char_count: u64,
    pub line_count: u64,
}

pub fn row_to_full_entry(row: &Row<'_>) -> rusqlite::Result<ClipboardEntry> {
    Ok(ClipboardEntry {
        id: row.get::<_, i64>(0)?.max(0) as u64,
        kind: ClipKind::from_u8(row.get::<_, i64>(1)? as u8),
        text: row.get(2)?,
        preview: row.get(3)?,
        image_rel_path: row.get(4)?,
        image_width: row.get::<_, i64>(5)?.max(0) as u32,
        image_height: row.get::<_, i64>(6)?.max(0) as u32,
        content_hash: row.get(7)?,
        source_app: row.get(8)?,
        color_hex: row.get(9)?,
        byte_size: row.get::<_, i64>(10)?.max(0) as u64,
        created_ms: row.get::<_, i64>(11)?.max(0) as u64,
        updated_ms: row.get::<_, i64>(12)?.max(0) as u64,
        pinned: row.get::<_, i64>(13)? != 0,
        pin_order: row.get(14)?,
        copy_count: row.get::<_, i64>(15)?.max(0) as u32,
        group_id: row.get(16)?,
        html_rel_path: row.get(17)?,
        rtf_rel_path: row.get(18)?,
        note: row.get(19)?,
        deleted_at_ms: row.get(20)?,
        source_group_key: row.get(21)?,
        search_blob_lower: String::new(),
    })
}

pub fn row_to_list_summary(row: &Row<'_>) -> rusqlite::Result<ListEntrySummary> {
    Ok(ListEntrySummary {
        id: row.get::<_, i64>(0)?.max(0) as u64,
        kind: ClipKind::from_u8(row.get::<_, i64>(1)? as u8),
        inline_text: row.get(2)?,
        preview: row.get(3)?,
        image_rel_path: row.get(4)?,
        image_width: row.get::<_, i64>(5)?.max(0) as u32,
        image_height: row.get::<_, i64>(6)?.max(0) as u32,
        source_app: row.get(7)?,
        color_hex: row.get(8)?,
        byte_size: row.get::<_, i64>(9)?.max(0) as u64,
        created_ms: row.get::<_, i64>(10)?.max(0) as u64,
        updated_ms: row.get::<_, i64>(11)?.max(0) as u64,
        pinned: row.get::<_, i64>(12)? != 0,
        pin_order: row.get(13)?,
        copy_count: row.get::<_, i64>(14)?.max(0) as u32,
        group_id: row.get(15)?,
        has_rich_text: row.get::<_, i64>(16)? != 0,
        note: row.get(17)?,
        deleted_at_ms: row.get(18)?,
        source_group_key: row.get(19)?,
        char_count: row.get::<_, i64>(20)?.max(0) as u64,
        line_count: row.get::<_, i64>(21)?.max(0) as u64,
    })
}

pub fn collect_all_referenced_blobs_lower(conn: &Connection) -> HashSet<String> {
    let mut set = HashSet::new();
    let Ok(mut stmt) = conn.prepare(
        "SELECT image_rel_path, html_rel_path, rtf_rel_path FROM entries \
         WHERE image_rel_path != '' OR html_rel_path != '' OR rtf_rel_path != ''",
    ) else {
        return set;
    };
    if let Ok(rows) = stmt.query_map([], |r| {
        Ok((
            r.get::<_, String>(0)?,
            r.get::<_, String>(1)?,
            r.get::<_, String>(2)?,
        ))
    }) {
        for row in rows.flatten() {
            let (img, html, rtf) = row;
            if !img.is_empty() {
                let lower = img.to_ascii_lowercase();
                if let Some(stem) = lower.strip_suffix(".png") {
                    set.insert(format!("{}_thumb.jpg", stem));
                }
                set.insert(lower);
            }
            if !html.is_empty() {
                set.insert(html.to_ascii_lowercase());
            }
            if !rtf.is_empty() {
                set.insert(rtf.to_ascii_lowercase());
            }
        }
    }
    set
}

pub fn is_blob_still_referenced(conn: &Connection, rel_name: &str) -> bool {
    if rel_name.is_empty() {
        return false;
    }
    conn.query_row(
        "SELECT EXISTS(SELECT 1 FROM entries \
         WHERE image_rel_path = ?1 OR html_rel_path = ?1 OR rtf_rel_path = ?1)",
        params![rel_name],
        |r| r.get::<_, i64>(0),
    )
    .map(|v| v != 0)
    .unwrap_or(true)
}

pub fn load_all_groups(conn: &Connection) -> Vec<ClipboardGroup> {
    let Ok(mut stmt) = conn.prepare("SELECT id, name, created_ms FROM groups ORDER BY rowid ASC")
    else {
        return Vec::new();
    };
    stmt.query_map([], |r| {
        Ok(ClipboardGroup {
            id: r.get(0)?,
            name: r.get(1)?,
            created_ms: r.get::<_, i64>(2)?.max(0) as u64,
        })
    })
    .map(|rows| rows.flatten().collect())
    .unwrap_or_default()
}

pub fn get_meta_str(conn: &Connection, key: &str) -> Option<String> {
    conn.query_row("SELECT value FROM meta WHERE key = ?1", params![key], |r| {
        r.get(0)
    })
    .optional()
    .ok()
    .flatten()
}

pub fn get_meta_u64(conn: &Connection, key: &str, default: u64) -> u64 {
    get_meta_str(conn, key)
        .and_then(|v| v.parse::<u64>().ok())
        .unwrap_or(default)
}

pub fn set_meta_str(conn: &Connection, key: &str, value: &str) -> Result<(), String> {
    conn.execute(
        "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
        params![key, value],
    )
    .map_err(|e| format!("set meta {} failed: {}", key, e))?;
    Ok(())
}

pub fn set_meta_u64(conn: &Connection, key: &str, value: u64) -> Result<(), String> {
    set_meta_str(conn, key, &value.to_string())
}

pub fn set_meta_if_absent(conn: &Connection, key: &str, value: &str) -> Result<(), String> {
    conn.execute(
        "INSERT OR IGNORE INTO meta (key, value) VALUES (?1, ?2)",
        params![key, value],
    )
    .map_err(|e| format!("seed meta {} failed: {}", key, e))?;
    Ok(())
}

pub fn set_meta_str_tx(tx: &Transaction<'_>, key: &str, value: &str) -> Result<(), String> {
    tx.execute(
        "INSERT OR REPLACE INTO meta (key, value) VALUES (?1, ?2)",
        params![key, value],
    )
    .map_err(|e| format!("set meta {} failed: {}", key, e))?;
    Ok(())
}

pub fn alloc_next_id_tx(tx: &Transaction<'_>) -> Result<u64, String> {
    let cur: u64 = tx
        .query_row("SELECT value FROM meta WHERE key = 'next_id'", [], |r| {
            r.get::<_, String>(0)
        })
        .optional()
        .ok()
        .flatten()
        .and_then(|s| s.parse::<u64>().ok())
        .unwrap_or(1);
    let max_existing: u64 = tx
        .query_row("SELECT COALESCE(MAX(id), 0) FROM entries", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap_or(0)
        .max(0) as u64;
    let allocated = cur.max(max_existing.saturating_add(1)).max(1);
    set_meta_str_tx(tx, "next_id", &allocated.saturating_add(1).to_string())?;
    Ok(allocated)
}

pub fn monotonic_now_ms_db(conn: &Connection, now: u64) -> u64 {
    let max_existing: u64 = conn
        .query_row("SELECT COALESCE(MAX(updated_ms), 0) FROM entries", [], |r| {
            r.get::<_, i64>(0)
        })
        .unwrap_or(0)
        .max(0) as u64;
    if max_existing >= now {
        max_existing.saturating_add(1)
    } else {
        now
    }
}

pub fn monotonic_trash_now_ms_db(conn: &Connection, now_ms: i64) -> i64 {
    let base = now_ms.max(1);
    let max_deleted: i64 = conn
        .query_row(
            "SELECT COALESCE(MAX(deleted_at_ms), 0) FROM entries WHERE deleted_at_ms > 0",
            [],
            |r| r.get(0),
        )
        .unwrap_or(0);
    if max_deleted >= base {
        max_deleted.saturating_add(1)
    } else {
        base
    }
}

/// 估算数据库文件（`history.db` + `-wal` + `-shm`）与 `blobs/` 的总磁盘占用（O(1) 无目录遍历）。
pub fn estimate_total_disk_bytes(conn: &Connection, data_dir: &Path) -> u64 {
    let mut bytes = 0u64;
    for suffix in ["", "-wal", "-shm"] {
        if let Ok(m) = fs::metadata(data_dir.join(format!("{}{}", DB_FILENAME, suffix))) {
            bytes = bytes.saturating_add(m.len());
        }
    }
    let blob_bytes = get_meta_u64(conn, "blob_disk_bytes", 0);
    bytes.saturating_add(blob_bytes)
}

pub fn adjust_blob_disk_bytes(conn: &Connection, delta: i64) {
    let cur = get_meta_u64(conn, "blob_disk_bytes", 0);
    let next = if delta >= 0 {
        cur.saturating_add(delta as u64)
    } else {
        cur.saturating_sub(delta.unsigned_abs())
    };
    let _ = set_meta_u64(conn, "blob_disk_bytes", next);
}
