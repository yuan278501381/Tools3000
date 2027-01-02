use super::*;
use crate::model::{base64_encode, parse_json};
use std::env;
use std::fs;

fn make_temp_dir(tag: &str) -> PathBuf {
    let p = env::temp_dir().join(format!("t3k_clip_test_{}_{}", tag, now_epoch_ms()));
    let _ = fs::remove_dir_all(&p);
    fs::create_dir_all(&p).unwrap();
    p
}

#[test]
fn persists_across_restart_deduplicates_and_protects_pinned_items() {
    let dir = make_temp_dir("persist");

    {
        let mut store = ClipboardStore::open(dir.clone());
        let id1 = store.add_item(0, "Hello Tools3000 世界级架构", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");
        assert!(id1 > 0);
        let id2 = store.add_item(0, "#10b981", "", 0, 0, "", "Figma.exe", 0, 50, 30, "", "");
        assert_ne!(id1, id2);
        let id3 = store.add_item(1, "", "img_abc123.png", 1920, 1080, "hash_img_1", "Tools3000.exe", 42000, 50, 30, "", "");
        assert!(id3 > id2);

        let id1_dup = store.add_item(0, "Hello Tools3000 世界级架构", "", 0, 0, "", "WindowsTerminal.exe", 0, 50, 30, "", "");
        assert_eq!(id1_dup, id1);

        assert_eq!(store.toggle_pin(id2), Some(true));
    }

    {
        let mut reopened = ClipboardStore::open(dir.clone());
        let all = reopened.query_json("", "all", "", 20, 0);
        assert!(all.contains("\"total\":3"), "actual={}", all);
        assert!(all.contains("\"kind\":\"color\""), "actual={}", all);
        assert!(all.contains("\"colorHex\":\"#10B981\""), "actual={}", all);
        assert!(all.contains("\"copyCount\":2"), "actual={}", all);
        assert!(all.contains("\"imageFile\":\"img_abc123.png\""), "actual={}", all);

        let search = reopened.query_json("世界级 terminal", "all", "", 20, 0);
        assert!(search.contains("\"matched\":1"), "actual={}", search);

        let removed = reopened.clear_history(true);
        assert_eq!(removed, 2);
        let after = reopened.query_json("", "all", "", 20, 0);
        assert!(after.contains("\"total\":1"));
        assert!(after.contains("#10B981"));
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn enforces_max_items_retention_and_gcs_orphan_blobs() {
    let dir = make_temp_dir("retention");
    let orphan_blob = blobs_dir(&dir).join("orphan_old.png");
    fs::create_dir_all(blobs_dir(&dir)).unwrap();
    fs::write(&orphan_blob, b"fake_png_bytes").unwrap();
    assert!(orphan_blob.exists());

    let mut store = ClipboardStore::open(dir.clone());
    let pinned_id = store.add_item(0, "Permanent Pinned Snippet", "", 0, 0, "", "Code.exe", 0, 20, 30, "", "");
    assert_eq!(store.toggle_pin(pinned_id), Some(true));

    let img_blob = blobs_dir(&dir).join("keep_img.png");
    fs::write(&img_blob, b"png_data").unwrap();
    let img_id = store.add_item(1, "", "keep_img.png", 100, 100, "img_hash_keep", "Snip.exe", 8, 20, 30, "", "");
    assert_eq!(store.toggle_pin(img_id), Some(true));

    for i in 0..35 {
        store.add_item(0, &format!("Transient entry #{}", i), "", 0, 0, "", "Notepad.exe", 0, 20, 30, "", "");
    }

    let stats = store.stats_json();
    assert!(stats.contains("\"totalCount\":22"), "stats={}", stats);
    assert!(stats.contains("\"pinnedCount\":2"), "stats={}", stats);
    assert!(!orphan_blob.exists());
    assert!(img_blob.exists());

    drop(store);
    let snap = dir.join("history.db");
    let mut raw = fs::read(&snap).unwrap();
    raw[10] ^= 0xFF;
    fs::write(&snap, &raw).unwrap();
    let recovered = ClipboardStore::open(dir.clone());
    assert!(recovered.query_json("", "all", "", 10, 0).contains("\"total\":0"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn supports_groups_batch_delete_inline_edit_and_rich_text_blob_gc() {
    let dir = make_temp_dir("rich_group_features");
    fs::create_dir_all(blobs_dir(&dir)).unwrap();
    let html_blob = blobs_dir(&dir).join("h_rich1.html");
    fs::write(&html_blob, b"<b>Bold Title</b>").unwrap();

    let id1: u64;
    let id2: u64;
    let id3: u64;
    {
        let mut store = ClipboardStore::open(dir.clone());
        id1 = store.add_item(0, "Bold Title", "", 0, 0, "", "Chrome.exe", 10, 50, 30, "h_rich1.html", "");
        id2 = store.add_item(0, "Second snippet", "", 0, 0, "", "Code.exe", 14, 50, 30, "", "");
        id3 = store.add_item(0, "Third snippet", "", 0, 0, "", "Code.exe", 13, 50, 30, "", "");

        // 列表项仅带 hasRichText 布尔标志，不携带大富文本内容；详情项带 htmlFile
        let list = store.query_json("", "all", "", 10, 0);
        assert!(list.contains("\"hasRichText\":true"), "list={}", list);
        assert!(!list.contains("\"htmlFile\""), "list should omit htmlFile: {}", list);
        let detail = store.get_item_json(id1).unwrap();
        assert!(detail.contains("\"htmlFile\":\"h_rich1.html\""), "detail={}", detail);

        // 创建分组 -> 归组 -> 筛选 -> 重命名
        let g_json = store.create_group("常用代码").unwrap();
        assert!(g_json.contains("\"id\":\"grp_1\""), "g={}", g_json);
        assert_eq!(store.set_items_group(&[id1, id2], "grp_1"), 2);
        let filtered = store.query_json("", "all", "grp_1", 10, 0);
        assert!(filtered.contains("\"matched\":2"), "filtered={}", filtered);
        assert!(store.rename_group("grp_1", "工作常用"));
        assert!(store.list_groups_json().contains("工作常用"));
    }

    // 重启恢复验证完整持久化
    {
        let mut reopened = ClipboardStore::open(dir.clone());
        assert!(reopened.list_groups_json().contains("\"count\":2"));

        // 纯文本内联编辑：更新文本并自动清理旧 HTML 富文本孤儿 blob
        assert!(reopened.update_item_text(id1, "#FF6600"));
        let edited = reopened.get_item_json(id1).unwrap();
        assert!(edited.contains("\"kind\":\"color\""), "edited={}", edited);
        assert!(edited.contains("\"colorHex\":\"#FF6600\""), "edited={}", edited);
        assert!(edited.contains("\"hasRichText\":false"), "edited={}", edited);
        assert!(!html_blob.exists(), "stale rich html blob should be GCed on plain-text edit");

        // 删除分组不删除条目
        assert!(reopened.delete_group("grp_1"));
        assert!(reopened.query_json("", "all", "", 10, 0).contains("\"total\":3"));

        // 批量删除支持 skip_pinned=true 与 false
        assert_eq!(reopened.toggle_pin(id2), Some(true));
        assert_eq!(reopened.delete_items_batch(&[id2, id3], true), 1);
        assert!(reopened.query_json("", "all", "", 10, 0).contains("\"total\":2"));
        assert_eq!(reopened.delete_items_batch(&[id1, id2], false), 2);
        assert!(reopened.query_json("", "all", "", 10, 0).contains("\"total\":0"));
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn excludes_pinned_items_in_non_pinned_categories_while_keeping_pinned_tab_intact() {
    let dir = make_temp_dir("exclude_pinned");
    let mut store = ClipboardStore::open(dir.clone());
    let id_pinned_text = store.add_item(0, "Pinned Alpha", "", 0, 0, "", "Code.exe", 12, 50, 30, "", "");
    let id_normal_text = store.add_item(0, "Normal Beta", "", 0, 0, "", "Notepad.exe", 11, 50, 30, "", "");
    let id_pinned_color = store.add_item(0, "#2563EB", "", 0, 0, "", "Figma.exe", 7, 50, 30, "", "");
    assert_eq!(store.toggle_pin(id_pinned_text), Some(true));
    assert_eq!(store.toggle_pin(id_pinned_color), Some(true));

    // 1. exclude_pinned=false 时，all 返回全部 3 条，pinnedCount=2, hiddenPinnedCount=0
    let all_with_pinned = store.query_json_with_options("", "all", "", 10, 0, false);
    assert!(all_with_pinned.contains("\"matched\":3"), "actual={}", all_with_pinned);
    assert!(all_with_pinned.contains("\"pinnedCount\":2"), "actual={}", all_with_pinned);
    assert!(all_with_pinned.contains("\"hiddenPinnedCount\":0"), "actual={}", all_with_pinned);

    // 2. exclude_pinned=true 时，all 与 text 仅返回非置顶项，hiddenPinnedCount=2
    let all_without_pinned = store.query_json_with_options("", "all", "", 10, 0, true);
    assert!(all_without_pinned.contains("\"total\":3"), "actual={}", all_without_pinned);
    assert!(all_without_pinned.contains("\"matched\":1"), "actual={}", all_without_pinned);
    assert!(all_without_pinned.contains("\"pinnedCount\":2"), "actual={}", all_without_pinned);
    assert!(all_without_pinned.contains("\"hiddenPinnedCount\":2"), "actual={}", all_without_pinned);
    assert!(all_without_pinned.contains("Normal Beta"), "actual={}", all_without_pinned);
    assert!(!all_without_pinned.contains("Pinned Alpha"), "actual={}", all_without_pinned);
    assert!(all_without_pinned.contains(&format!("\"id\":{}", id_normal_text)));

    let text_without_pinned = store.query_json_with_options("", "text", "", 10, 0, true);
    assert!(text_without_pinned.contains("\"matched\":1"), "actual={}", text_without_pinned);
    assert!(text_without_pinned.contains("\"hiddenPinnedCount\":2"), "actual={}", text_without_pinned);

    // 3. pinned 分类下即便传 exclude_pinned=true，依然完整保留全部置顶条目
    let pinned_tab = store.query_json_with_options("", "pinned", "", 10, 0, true);
    assert!(pinned_tab.contains("\"matched\":2"), "actual={}", pinned_tab);
    assert!(pinned_tab.contains("\"hiddenPinnedCount\":0"), "actual={}", pinned_tab);
    assert!(pinned_tab.contains("Pinned Alpha"), "actual={}", pinned_tab);
    assert!(pinned_tab.contains("#2563EB"), "actual={}", pinned_tab);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn persists_via_page_cache_and_flushes_durably_on_shutdown() {
    let dir = make_temp_dir("durable_flush");
    {
        let mut store = ClipboardStore::open(dir.clone());
        assert!(!store.is_pending_durable_sync());
        let id = store.add_item(0, "Fast Page Cache Entry", "", 0, 0, "", "Weixin.exe", 21, 50, 30, "", "");
        assert!(id > 0);
        assert!(store.is_pending_durable_sync());
        // 页缓存原子写后立即可被重启重读
        let mid_reopen = ClipboardStore::open(dir.clone());
        assert!(mid_reopen.query_json("", "all", "", 10, 0).contains("Fast Page Cache Entry"));
        // 退出前执行一次物理落盘同步并清脏标志
        store.flush_durable();
        assert!(!store.is_pending_durable_sync());
    }
    let reopened = ClipboardStore::open(dir.clone());
    assert!(reopened.query_json("", "all", "", 10, 0).contains("Fast Page Cache Entry"));
    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn gc_preserves_live_thumbnails_and_removes_orphan_thumbnails() {
    let dir = make_temp_dir("thumb_gc");
    let blobs = blobs_dir(&dir);
    fs::create_dir_all(&blobs).unwrap();

    let live_png = blobs.join("live123456.png");
    let live_thumb = blobs.join("live123456_thumb.jpg");
    let orphan_thumb = blobs.join("stale99999_thumb.jpg");
    fs::write(&live_png, b"png").unwrap();
    fs::write(&live_thumb, b"jpg").unwrap();
    fs::write(&orphan_thumb, b"orphan_jpg").unwrap();

    let mut store = ClipboardStore::open(dir.clone());
    let img_id = store.add_item(1, "", "live123456.png", 1920, 1080, "hash_live_img", "Snip.exe", 1234, 50, 30, "", "");
    let txt_id = store.add_item(0, "trigger initial gc", "", 0, 0, "", "Code.exe", 18, 50, 30, "", "");
    assert!(store.delete_item(txt_id));

    // 活跃图片及其派生 _thumb.jpg 必须保留，孤儿 _thumb.jpg 应被清理
    assert!(live_png.exists());
    assert!(live_thumb.exists());
    assert!(!orphan_thumb.exists());

    // 软删除图片条目移入回收站期间，原图 PNG 与派生 _thumb.jpg 必须无损保留；
    // 彻底删除后方物理清理零残留
    assert!(store.delete_item(img_id));
    assert!(live_png.exists());
    assert!(live_thumb.exists());
    assert_eq!(store.purge_trash_items(&[img_id]), 1);
    assert!(!live_png.exists());
    assert!(!live_thumb.exists());

    let _ = fs::remove_dir_all(&dir);
}

fn extract_item_ids_in_order(query_json: &str) -> Vec<u64> {
    let mut ids = Vec::new();
    let needle = "\"id\":";
    let mut rest = query_json;
    while let Some(idx) = rest.find(needle) {
        let after = &rest[idx + needle.len()..];
        let end = after
            .find(|c: char| !c.is_ascii_digit())
            .unwrap_or(after.len());
        if let Ok(id) = after[..end].parse::<u64>() {
            ids.push(id);
        }
        rest = &after[end..];
    }
    ids
}

#[test]
fn deduplicates_same_text_with_different_html_source_url_and_gcs_stale_blob() {
    let dir = make_temp_dir("dedup_html_source_url");
    let blobs = blobs_dir(&dir);
    fs::create_dir_all(&blobs).unwrap();

    let html_v1 = blobs.join("h_page_a_0001.html");
    let html_v2 = blobs.join("h_page_b_0002.html");
    fs::write(&html_v1, b"SourceURL:https://a.example\n<b>Tools3000</b>").unwrap();
    fs::write(&html_v2, b"SourceURL:https://b.example\n<b>Tools3000</b>").unwrap();

    let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);
    let id1 = store.add_item(0, "Tools3000", "", 0, 0, "", "chrome.exe", 9, 50, 30, "h_page_a_0001.html", "");
    let id2 = store.add_item(0, "Another item", "", 0, 0, "", "Code.exe", 12, 50, 30, "", "");
    assert_ne!(id1, id2);

    // 从不同网页复制相同纯文本（不同 HTML SourceURL 对应不同 html_rel_path）应命中去重并浮顶至第 1 位
    let id1_dup = store.add_item(0, "Tools3000", "", 0, 0, "", "msedge.exe", 9, 50, 30, "h_page_b_0002.html", "");
    assert_eq!(id1_dup, id1);

    let list = store.query_json("", "all", "", 10, 0);
    assert!(list.contains("\"total\":2"), "list={}", list);
    assert_eq!(extract_item_ids_in_order(&list), vec![id1, id2]);

    let detail = store.get_item_json(id1).unwrap();
    assert!(detail.contains("\"copyCount\":2"), "detail={}", detail);
    assert!(detail.contains("\"htmlFile\":\"h_page_b_0002.html\""), "detail={}", detail);
    assert!(detail.contains("\"sourceApp\":\"msedge.exe\""), "detail={}", detail);

    // 旧的孤儿富文本 HTML blob 必须已被 GC，新的保留
    assert!(!html_v1.exists(), "stale html_v1 should be GCed on dedup replacement");
    assert!(html_v2.exists(), "latest html_v2 must be kept");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn deduplicates_crlf_and_lf_newlines_and_promotes_to_top_of_unpinned() {
    let dir = make_temp_dir("dedup_crlf_lf");
    let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);

    let pinned_id = store.add_item(0, "Pinned Top", "", 0, 0, "", "Code.exe", 10, 50, 30, "", "");
    assert_eq!(store.toggle_pin(pinned_id), Some(true));

    let id_crlf = store.add_item(0, "line1\r\nline2\r\nline3", "", 0, 0, "", "Notepad.exe", 0, 50, 30, "", "");
    let id_mid = store.add_item(0, "middle entry", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");

    // 相同文本仅换行符不同（\n 替换 \r\n）应去重并浮顶至未固定区第 1 位（紧跟置顶区之后）
    let id_lf = store.add_item(0, "line1\nline2\nline3", "", 0, 0, "", "WindowsTerminal.exe", 0, 50, 30, "", "");
    assert_eq!(id_lf, id_crlf);

    // 孤立 \r 也应归一化到同一指纹
    let id_cr = store.add_item(0, "line1\rline2\rline3", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");
    assert_eq!(id_cr, id_crlf);

    let list = store.query_json("", "all", "", 10, 0);
    assert!(list.contains("\"total\":3"), "list={}", list);
    assert_eq!(extract_item_ids_in_order(&list), vec![pinned_id, id_crlf, id_mid]);

    let detail = store.get_item_json(id_crlf).unwrap();
    assert!(detail.contains("\"copyCount\":3"), "detail={}", detail);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn migrates_legacy_duplicate_entries_idempotently_on_open() {
    use crate::storage::save_snapshot;

    let dir = make_temp_dir("legacy_migration");
    let blobs = blobs_dir(&dir);
    fs::create_dir_all(&blobs).unwrap();
    let old_html = blobs.join("h_legacy_old.html");
    let new_html = blobs.join("h_legacy_new.html");
    fs::write(&old_html, b"<span>old</span>").unwrap();
    fs::write(&new_html, b"<span>new</span>").unwrap();

    let group = ClipboardGroup {
        id: "grp_1".to_string(),
        name: "Work".to_string(),
        created_ms: 1000,
    };
    // 模拟老版本因 html_rel_path 不同与 \r\n/\n 不同产生的 2 条重复历史
    let mut e_old = ClipboardEntry {
        id: 1,
        kind: ClipKind::Text,
        text: "Alpha\r\nBeta".to_string(),
        preview: String::new(),
        image_rel_path: String::new(),
        image_width: 0,
        image_height: 0,
        content_hash: "legacy_hash_with_html_1".to_string(),
        source_app: "chrome.exe".to_string(),
        color_hex: String::new(),
        byte_size: 11,
        created_ms: 10_000,
        updated_ms: 12_000,
        pinned: true,
        pin_order: 0,
        copy_count: 2,
        group_id: "grp_1".to_string(),
        html_rel_path: "h_legacy_old.html".to_string(),
        rtf_rel_path: String::new(),
        note: String::new(),
        deleted_at_ms: 0,
        source_group_key: String::new(),
        search_blob_lower: String::new(),
    };
    e_old.rebuild_derived_fields();

    let mut e_new = ClipboardEntry {
        id: 2,
        kind: ClipKind::Text,
        text: "Alpha\nBeta".to_string(),
        preview: String::new(),
        image_rel_path: String::new(),
        image_width: 0,
        image_height: 0,
        content_hash: "legacy_hash_with_html_2".to_string(),
        source_app: "msedge.exe".to_string(),
        color_hex: String::new(),
        byte_size: 10,
        created_ms: 20_000,
        updated_ms: 30_000,
        pinned: false,
        pin_order: 0,
        copy_count: 3,
        group_id: String::new(),
        html_rel_path: "h_legacy_new.html".to_string(),
        rtf_rel_path: String::new(),
        note: String::new(),
        deleted_at_ms: 0,
        source_group_key: String::new(),
        search_blob_lower: String::new(),
    };
    e_new.rebuild_derived_fields();

    save_snapshot(&dir, 3, 2, &[group], &[e_old, e_new]).unwrap();

    {
        let store = ClipboardStore::open_with_dedup(dir.clone(), true);
        let list = store.query_json("", "all", "", 10, 0);
        assert!(list.contains("\"total\":1"), "list={}", list);
        assert!(list.contains("\"pinned\":true"), "must preserve pinned: {}", list);
        assert!(list.contains("\"groupId\":\"grp_1\""), "must preserve group_id: {}", list);
        assert!(list.contains("\"copyCount\":5"), "must sum copy_count 2+3=5: {}", list);
        assert!(list.contains("\"updatedAt\":30000"), "must preserve max updated_ms: {}", list);
        assert!(!old_html.exists(), "old orphan rich html should be GCed");
        assert!(new_html.exists(), "latest rich html should be preserved");
    }

    // 再次打开必须幂等（不再改动 copy_count 且无多余脏写标记）
    {
        let reopened = ClipboardStore::open_with_dedup(dir.clone(), true);
        assert!(!reopened.is_pending_durable_sync());
        let list = reopened.query_json("", "all", "", 10, 0);
        assert!(list.contains("\"total\":1"), "list={}", list);
        assert!(list.contains("\"copyCount\":5"), "idempotent reopen copyCount: {}", list);
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn merges_conflict_on_update_item_text_and_respects_dedup_disabled() {
    let dir = make_temp_dir("edit_conflict_and_dedup_toggle");
    let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);
    let _ = store.create_group("Fav");
    let id1 = store.add_item(0, "Target Content", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");
    assert_eq!(store.toggle_pin(id1), Some(true));
    assert_eq!(store.set_items_group(&[id1], "grp_1"), 1);
    let id2 = store.add_item(0, "Draft Content", "", 0, 0, "", "Notepad.exe", 0, 50, 30, "", "");

    // 编辑 id2 使其与 id1 文本冲突（换行不同也应归一化识别冲突），安全合重并保留 pinned / group / copy_count
    assert!(store.update_item_text(id2, "Target Content"));
    let list = store.query_json("", "all", "", 10, 0);
    assert!(list.contains("\"total\":1"), "list={}", list);
    let detail = store.get_item_json(id2).unwrap();
    assert!(detail.contains("\"pinned\":true"), "detail={}", detail);
    assert!(detail.contains("\"groupId\":\"grp_1\""), "detail={}", detail);
    assert!(detail.contains("\"copyCount\":2"), "detail={}", detail);

    // 关闭去重开关后，允许保留完全相同的重复条目
    store.set_dedup_enabled(false);
    let id3 = store.add_item(0, "Repeat Allowed", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");
    let id4 = store.add_item(0, "Repeat Allowed", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");
    assert_ne!(id3, id4);
    assert!(store.query_json("", "all", "", 10, 0).contains("\"total\":3"));

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn touch_item_refreshes_updated_ms_and_promotes_to_top() {
    let dir = make_temp_dir("touch_promote");
    let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);

    let id1 = store.add_item(0, "First item", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");
    let id2 = store.add_item(0, "Second item", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");
    let id3 = store.add_item(0, "Third item", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");

    let before = store.query_json("", "all", "", 10, 0);
    assert_eq!(extract_item_ids_in_order(&before), vec![id3, id2, id1]);

    // touch id1（now_ms = 0 自动单调浮顶至未固定区第 1 位）
    assert!(store.touch_item(id1, 0));
    let after = store.query_json("", "all", "", 10, 0);
    assert_eq!(extract_item_ids_in_order(&after), vec![id1, id3, id2]);

    // 显式指定更大的 now_ms 浮顶 id2，并验证持久化生效
    let explicit_ts = now_epoch_ms().saturating_add(60_000);
    assert!(store.touch_item(id2, explicit_ts));
    let after_explicit = store.query_json("", "all", "", 10, 0);
    assert_eq!(extract_item_ids_in_order(&after_explicit), vec![id2, id1, id3]);
    assert!(store.get_item_json(id2).unwrap().contains(&format!("\"updatedAt\":{}", explicit_ts)));
    assert!(!store.touch_item(999_999, 0));

    let reopened = ClipboardStore::open_with_dedup(dir.clone(), true);
    let reopened_list = reopened.query_json("", "all", "", 10, 0);
    assert_eq!(extract_item_ids_in_order(&reopened_list), vec![id2, id1, id3]);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn filtered_backup_export_enforces_mece_types_image_size_guards_and_no_file_read() {
    let dir = make_temp_dir("backup_filter_export");
    let blobs = blobs_dir(&dir);
    fs::create_dir_all(&blobs).unwrap();

    let small_png = b"\x89PNG\r\n\x1a\nSMALL_IMAGE_PAYLOAD_1234";
    let big_png = vec![0xABu8; 4096];
    fs::write(blobs.join("small_img.png"), small_png).unwrap();
    fs::write(blobs.join("big_img.png"), &big_png).unwrap();
    fs::write(blobs.join("rich_a.html"), b"<b>Hello Rich</b>").unwrap();

    let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);
    let g_json = store.create_group("设计素材").unwrap();
    assert!(g_json.contains("\"id\":\"grp_1\""));

    let id_txt = store.add_item(0, "Tools3000 统一备份", "", 0, 0, "", "Code.exe", 0, 50, 30, "rich_a.html", "");
    let id_col = store.add_item(0, "#2563EB", "", 0, 0, "", "Figma.exe", 0, 50, 30, "", "");
    let id_img_small = store.add_item(1, "", "small_img.png", 320, 180, "hash_small", "Snip.exe", small_png.len() as u64, 50, 30, "", "");
    let _id_img_big = store.add_item(1, "", "big_img.png", 1920, 1080, "hash_big", "Snip.exe", big_png.len() as u64, 50, 30, "", "");
    // 文件类型指向一个并不存在的巨大路径，验证仅导出路径元数据绝不读取实体文件
    let _id_file = store.add_item(2, "Z:\\nonexistent\\huge_4gb_video.mkv", "", 0, 0, "", "explorer.exe", 0, 50, 30, "", "");

    assert_eq!(store.toggle_pin(id_col), Some(true));
    assert_eq!(store.set_items_group(&[id_txt, id_img_small], "grp_1"), 2);

    // 1. 仅勾选 text + color：0 图片、0 文件泄漏
    let text_color_json = store.export_filtered_json(true, true, false, false, 2048, 8192, 500);
    let parsed = parse_json(&text_color_json).expect("valid json");
    let counts = parsed.get("counts").unwrap();
    assert_eq!(counts.get("text").and_then(|v| v.as_u64()), Some(1));
    assert_eq!(counts.get("color").and_then(|v| v.as_u64()), Some(1));
    assert_eq!(counts.get("image").and_then(|v| v.as_u64()), Some(0));
    assert_eq!(counts.get("file").and_then(|v| v.as_u64()), Some(0));
    assert!(!text_color_json.contains("imageBase64"));
    assert!(!text_color_json.contains("huge_4gb_video.mkv"));
    assert!(text_color_json.contains("htmlBase64"));

    // 2. 仅勾选 text（不勾 color）：严禁夹带 Color 条目
    let text_only_json = store.export_filtered_json(true, false, false, false, 2048, 8192, 500);
    let p_text = parse_json(&text_only_json).expect("valid json");
    assert_eq!(p_text.get("counts").unwrap().get("text").and_then(|v| v.as_u64()), Some(1));
    assert_eq!(p_text.get("counts").unwrap().get("color").and_then(|v| v.as_u64()), Some(0));
    assert!(!text_only_json.contains("#2563EB"));

    // 3. 全选但单图上限 1024B：小图导出、大图安全跳过计入 skippedImages=1，文件仅导出路径
    let all_json = store.export_filtered_json(true, true, true, true, 1024, 8192, 500);
    let p_all = parse_json(&all_json).expect("valid json");
    let c_all = p_all.get("counts").unwrap();
    assert_eq!(c_all.get("text").and_then(|v| v.as_u64()), Some(1));
    assert_eq!(c_all.get("color").and_then(|v| v.as_u64()), Some(1));
    assert_eq!(c_all.get("image").and_then(|v| v.as_u64()), Some(1));
    assert_eq!(c_all.get("file").and_then(|v| v.as_u64()), Some(1));
    assert_eq!(c_all.get("skippedImages").and_then(|v| v.as_u64()), Some(1));
    assert!(all_json.contains("huge_4gb_video.mkv"));

    // 4. 往返导入到全新空库：验证图片字节、富文本 HTML、分组映射与置顶态 100% 还原 + 幂等去重
    let dir_dest = make_temp_dir("backup_filter_import_dest");
    {
        let mut dest = ClipboardStore::open_with_dedup(dir_dest.clone(), true);
        let imported = dest
            .import_filtered_json(&all_json, true, true, true, true)
            .expect("import ok");
        assert_eq!(imported, 4);

        // 再次重复导入同一包：幂等去重，新增 0 条
        let dup_imported = dest
            .import_filtered_json(&all_json, true, true, true, true)
            .expect("idempotent reimport ok");
        assert_eq!(dup_imported, 0);

        let stats = dest.stats_json();
        assert!(stats.contains("\"totalCount\":4"), "stats={}", stats);
        assert!(stats.contains("\"pinnedCount\":1"), "stats={}", stats);
        assert!(stats.contains("\"groupCount\":1"), "stats={}", stats);
        assert!(stats.contains("\"imageCount\":1"), "stats={}", stats);
        assert!(stats.contains("\"filesCount\":1"), "stats={}", stats);
        assert!(stats.contains("\"colorCount\":1"), "stats={}", stats);

        let groups_json = dest.list_groups_json();
        assert!(groups_json.contains("设计素材"), "groups={}", groups_json);
        assert!(groups_json.contains("\"count\":2"), "groups={}", groups_json);

        // 验证导入的图片落盘字节与原图逐字节一致
        let img_query = dest.query_json("", "image", "", 10, 0);
        let img_parsed = parse_json(&img_query).unwrap();
        let img_file = img_parsed
            .get("items")
            .and_then(|v| v.as_array())
            .and_then(|a| a.first())
            .and_then(|o| o.get("imageFile"))
            .and_then(|v| v.as_str())
            .unwrap();
        let restored_bytes = fs::read(crate::blob_store::resolve_blob_read_path(
            &blobs_dir(&dir_dest),
            img_file,
        ))
        .unwrap();
        assert_eq!(restored_bytes.as_slice(), small_png);
    }

    // 重启目标库确认持久化落盘无损
    {
        let reopened = ClipboardStore::open_with_dedup(dir_dest.clone(), true);
        assert!(reopened.stats_json().contains("\"totalCount\":4"));
    }

    let _ = fs::remove_dir_all(&dir);
    let _ = fs::remove_dir_all(&dir_dest);
}

#[test]
fn filtered_backup_import_blocks_path_traversal_and_malicious_extensions() {
    let dir = make_temp_dir("backup_traversal_block");
    let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);
    let payload = format!(
        "{{\"version\":1,\"groups\":[],\"entries\":[\
            {{\"kind\":\"image\",\"imageFile\":\"../../evil.png\",\"imageExt\":\"png\",\"imageBase64\":\"{}\"}},\
            {{\"kind\":\"image\",\"imageExt\":\"../exe\",\"imageBase64\":\"{}\"}},\
            {{\"kind\":\"image\",\"imageExt\":\"bat\",\"imageBase64\":\"{}\"}},\
            {{\"kind\":\"text\",\"text\":\"Safe Entry\"}}\
        ]}}",
        base64_encode(b"bad1"),
        base64_encode(b"bad2"),
        base64_encode(b"bad3"),
    );

    let imported = store
        .import_filtered_json(&payload, true, true, true, true)
        .expect("safe entries still succeed while malicious ones blocked");
    assert_eq!(imported, 1);
    assert!(store.stats_json().contains("\"imageCount\":0"));
    assert!(store.stats_json().contains("\"textCount\":1"));
    assert!(!dir.join("evil.png").exists());
    assert!(!dir.parent().unwrap().join("evil.png").exists());

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn filtered_backup_enforces_total_image_budget_and_selective_import_scope() {
    let dir_src = make_temp_dir("backup_budget_src");
    let dir_dst = make_temp_dir("backup_budget_dst");
    let blobs = blobs_dir(&dir_src);
    fs::create_dir_all(&blobs).unwrap();

    let img1 = vec![0x11u8; 600];
    let img2 = vec![0x22u8; 600];
    fs::write(blobs.join("img1.png"), &img1).unwrap();
    fs::write(blobs.join("img2.png"), &img2).unwrap();

    let mut src = ClipboardStore::open_with_dedup(dir_src.clone(), true);
    src.add_item(0, "Plain text note", "", 0, 0, "", "Code.exe", 0, 50, 30, "", "");
    src.add_item(0, "#EF4444", "", 0, 0, "", "Figma.exe", 0, 50, 30, "", "");
    src.add_item(1, "", "img1.png", 100, 100, "h_img_1", "Snip.exe", 600, 50, 30, "", "");
    src.add_item(1, "", "img2.png", 100, 100, "h_img_2", "Snip.exe", 600, 50, 30, "", "");
    src.add_item(2, "D:\\work\\spec.pdf", "", 0, 0, "", "explorer.exe", 0, 50, 30, "", "");

    // 单图上限 1000B 但总图片预算仅 1000B：第 1 张通过，第 2 张超累计预算被跳过
    let exported = src.export_filtered_json(true, true, true, true, 1000, 1000, 500);
    let parsed = parse_json(&exported).unwrap();
    let counts = parsed.get("counts").unwrap();
    assert_eq!(counts.get("image").and_then(|v| v.as_u64()), Some(1));
    assert_eq!(counts.get("skippedImages").and_then(|v| v.as_u64()), Some(1));

    // 目标库选择性导入：仅勾选 text + color，严禁导入 image 或 files
    let mut dst = ClipboardStore::open_with_dedup(dir_dst.clone(), true);
    let imported = dst
        .import_filtered_json(&exported, true, true, false, false)
        .expect("selective import ok");
    assert_eq!(imported, 2);
    let stats = dst.stats_json();
    assert!(stats.contains("\"textCount\":1"), "stats={}", stats);
    assert!(stats.contains("\"colorCount\":1"), "stats={}", stats);
    assert!(stats.contains("\"imageCount\":0"), "stats={}", stats);
    assert!(stats.contains("\"filesCount\":0"), "stats={}", stats);

    let _ = fs::remove_dir_all(&dir_src);
    let _ = fs::remove_dir_all(&dir_dst);
}

#[test]
fn source_group_key_append_vs_replace_base_preserves_metadata_and_gcs_old_blobs() {
    let dir = make_temp_dir("reannotate_group_policy");
    let blobs = blobs_dir(&dir);
    fs::create_dir_all(&blobs).unwrap();

    let v1_png = blobs.join("shot_v1.png");
    let v1_thumb = blobs.join("shot_v1_thumb.jpg");
    let v2_png = blobs.join("shot_v2.png");
    let v2_thumb = blobs.join("shot_v2_thumb.jpg");
    let v3_png = blobs.join("shot_v3.png");
    let v3_thumb = blobs.join("shot_v3_thumb.jpg");
    let other_png = blobs.join("other_img.png");
    for p in [&v1_png, &v1_thumb, &v2_png, &v2_thumb, &v3_png, &v3_thumb, &other_png] {
        fs::write(p, b"blob").unwrap();
    }

    let base_hash = "0123456789abcdef0123456789abcdef0123456789abcdef0123456789abcdef";

    {
        let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);
        let _ = store.create_group("设计标注");

        // 1. append 模式（replace_same_group=false）：同一底图两次修改追加 2 条记录，均保留 source_group_key
        let id1 = store.add_item_with_group(
            ClipKind::Image as u8, "", "shot_v1.png", 800, 600, "hash_v1", "Tools3000.exe",
            1024, 50, 30, "", "", base_hash, false,
        );
        let id_other = store.add_item_with_group(
            ClipKind::Image as u8, "", "other_img.png", 400, 300, "hash_other", "Tools3000.exe",
            512, 50, 30, "", "", "", false,
        );
        let id2 = store.add_item_with_group(
            ClipKind::Image as u8, "", "shot_v2.png", 820, 610, "hash_v2", "Tools3000.exe",
            2048, 50, 30, "", "", base_hash, false,
        );
        assert_ne!(id1, id2);
        assert!(store.set_item_note(id2, "终稿标注"));
        assert_eq!(store.set_items_group(&[id2], "grp_1"), 1);
        assert_eq!(store.toggle_pin(id2), Some(true));

        let after_append = store.query_json("", "image", "", 20, 0);
        assert!(after_append.contains("\"total\":3"), "append must keep all 3: {}", after_append);
        assert!(v1_png.exists() && v2_png.exists() && other_png.exists());

        // 2. replace_base 模式（replace_same_group=true）：
        //    原位覆盖最新同底图条目 id2（保留备注、分组、置顶态），并清除同组未置顶旧条 id1 且 GC 旧图/缩略图
        let id3 = store.add_item_with_group(
            ClipKind::Image as u8, "", "shot_v3.png", 900, 640, "hash_v3", "Tools3000.exe",
            3072, 50, 30, "", "", base_hash, true,
        );
        assert_eq!(id3, id2, "replace_base must update latest same-group item in place");

        let detail = store.get_item_json(id2).unwrap();
        assert!(detail.contains("\"imageFile\":\"shot_v3.png\""), "detail={}", detail);
        assert!(detail.contains("\"imageWidth\":900"), "detail={}", detail);
        assert!(detail.contains("\"imageHeight\":640"), "detail={}", detail);
        assert!(detail.contains("\"byteSize\":3072"), "detail={}", detail);
        assert!(detail.contains("\"note\":\"终稿标注\""), "must preserve note: {}", detail);
        assert!(detail.contains("\"groupId\":\"grp_1\""), "must preserve group: {}", detail);
        assert!(detail.contains("\"pinned\":true"), "must preserve pin: {}", detail);
        assert!(detail.contains(base_hash), "must persist sourceGroupKey: {}", detail);

        let after_replace = store.query_json("", "image", "", 20, 0);
        assert!(after_replace.contains("\"total\":2"), "must drop old unpinned same-group item: {}", after_replace);
        assert!(!v1_png.exists() && !v1_thumb.exists(), "v1 blobs must be GCed");
        assert!(!v2_png.exists() && !v2_thumb.exists(), "v2 blobs must be GCed");
        assert!(v3_png.exists() && v3_thumb.exists(), "v3 blobs must survive");
        assert!(other_png.exists(), "unrelated image must survive");

        // 3. 验证清空历史收集接口严格保护置顶条目
        let clear_keep_pinned = store.collect_image_files_for_clear_json(true);
        assert!(clear_keep_pinned.contains("other_img.png"), "clear={}", clear_keep_pinned);
        assert!(!clear_keep_pinned.contains("shot_v3.png"), "pinned item must not be collected: {}", clear_keep_pinned);
        let clear_all = store.collect_image_files_for_clear_json(false);
        assert!(clear_all.contains("other_img.png") && clear_all.contains("shot_v3.png"), "clear_all={}", clear_all);

        // 验证删除指定 ID 收集接口
        let del_other = store.collect_image_files_for_delete_json(&[id_other], false, false);
        assert_eq!(del_other, "[\"other_img.png\"]");

        store.flush_durable();
    }

    // 4. 重启后 V5 快照完整恢复 source_group_key
    {
        let reopened = ClipboardStore::open_with_dedup(dir.clone(), true);
        let items = reopened.query_json("", "image", "", 20, 0);
        assert!(items.contains("\"total\":2"), "reopened={}", items);
        assert!(items.contains(base_hash), "source_group_key must persist across restart: {}", items);
    }

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn legacy_v4_snapshot_deserializes_with_empty_source_group_key() {
    let dir = make_temp_dir("legacy_v4_compat");
    let blobs = blobs_dir(&dir);
    fs::create_dir_all(&blobs).unwrap();
    fs::write(blobs.join("legacy_v4.png"), b"png").unwrap();

    // 手工构造一份严格符合 V4 二进制格式的 history.t3k（无 source_group_key 字段）
    let mut payload: Vec<u8> = Vec::new();
    payload.extend_from_slice(b"T3KCLIP1");
    payload.extend_from_slice(&4u32.to_le_bytes()); // FORMAT_VERSION_V4
    payload.extend_from_slice(&2u64.to_le_bytes()); // next_id
    payload.extend_from_slice(&1u64.to_le_bytes()); // next_group_id
    payload.extend_from_slice(&0u32.to_le_bytes()); // group_count
    payload.extend_from_slice(&1u32.to_le_bytes()); // record_count

    let push_s = |buf: &mut Vec<u8>, s: &str| {
        buf.extend_from_slice(&(s.len() as u32).to_le_bytes());
        buf.extend_from_slice(s.as_bytes());
    };
    payload.extend_from_slice(&1u64.to_le_bytes()); // id
    payload.push(ClipKind::Image as u8);
    payload.push(1u8); // pinned
    payload.extend_from_slice(&2u32.to_le_bytes()); // copy_count
    payload.extend_from_slice(&640u32.to_le_bytes()); // w
    payload.extend_from_slice(&480u32.to_le_bytes()); // h
    payload.extend_from_slice(&3u64.to_le_bytes()); // byte_size
    payload.extend_from_slice(&1000u64.to_le_bytes()); // created_ms
    payload.extend_from_slice(&2000u64.to_le_bytes()); // updated_ms
    push_s(&mut payload, "Image 640x480");
    push_s(&mut payload, "legacy_v4.png");
    push_s(&mut payload, "legacy_v4_hash");
    push_s(&mut payload, "Snip.exe");
    push_s(&mut payload, ""); // color_hex
    push_s(&mut payload, ""); // group_id
    push_s(&mut payload, ""); // html_rel_path
    push_s(&mut payload, ""); // rtf_rel_path
    push_s(&mut payload, "老版本图片"); // note (V2)
    payload.extend_from_slice(&0i64.to_le_bytes()); // deleted_at_ms (V3)
    payload.extend_from_slice(&5i64.to_le_bytes()); // pin_order (V4)

    let mut h: u64 = 0xcbf2_9ce4_8422_2325;
    for &b in &payload {
        h ^= b as u64;
        h = h.wrapping_mul(0x0000_0100_0000_01b3);
    }
    payload.extend_from_slice(&h.to_le_bytes());
    fs::write(dir.join("history.t3k"), &payload).unwrap();

    let store = ClipboardStore::open_with_dedup(dir.clone(), true);
    let detail = store.get_item_json(1).expect("legacy V4 entry must load");
    assert!(detail.contains("\"imageFile\":\"legacy_v4.png\""), "detail={}", detail);
    assert!(detail.contains("\"note\":\"老版本图片\""), "detail={}", detail);
    assert!(detail.contains("\"pinOrder\":5"), "detail={}", detail);
    assert!(!detail.contains("sourceGroupKey"), "legacy V4 entry should default empty group key: {}", detail);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn supports_unlimited_max_items_zero_and_up_to_one_million() {
    let dir = make_temp_dir("unlimited_and_million");
    let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);

    // 1. max_items == 0 表示无限制：写入 150 条普通记录绝不触发裁剪
    for i in 0..150u32 {
        let id = store.add_item(
            ClipKind::Text as u8,
            &format!("unlimited_entry_{i}"),
            "",
            0,
            0,
            "",
            "Code.exe",
            0,
            0,
            0,
            "",
            "",
        );
        assert!(id > 0);
    }
    let stats_unlim = store.stats_json();
    assert!(stats_unlim.contains("\"totalCount\":150"), "stats={}", stats_unlim);

    // 2. max_items == 1_000_000（百万级上限）：写入与 prune 均保留全部记录
    let removed_m = store.prune(1_000_000, 0);
    assert_eq!(removed_m, 0);
    assert!(store.stats_json().contains("\"totalCount\":150"));

    // 3. 置顶 3 条后将上限降为 50：普通记录裁剪至 50，3 条置顶绝对豁免 -> 总计 53 条
    for pin_id in [1u64, 2, 3] {
        assert_eq!(store.toggle_pin(pin_id), Some(true));
    }
    let removed = store.prune(50, 0);
    assert_eq!(removed, 97);
    let stats_after = store.stats_json();
    assert!(stats_after.contains("\"totalCount\":53"), "stats={}", stats_after);
    assert!(stats_after.contains("\"pinnedCount\":3"), "stats={}", stats_after);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn enforces_image_storage_disk_quota_lru_while_protecting_pinned_and_text() {
    let dir = make_temp_dir("image_quota_lru");
    let blobs = blobs_dir(&dir);
    let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);

    // 写入 2 条普通文本（绝不可被图片配额误删）
    let t1 = store.add_item(ClipKind::Text as u8, "keep_text_alpha", "", 0, 0, "", "notepad.exe", 0, 0, 0, "", "");
    let t2 = store.add_item(ClipKind::Text as u8, "keep_text_beta", "", 0, 0, "", "notepad.exe", 0, 0, 0, "", "");
    assert!(t1 > 0 && t2 > 0);

    // 写入 6 张约 350 KB 的分桶图片（总计 ~2.1 MB），并将最老的第 0 张置顶保护
    let mut img_ids = Vec::new();
    let mut img_files = Vec::new();
    for i in 0..6u32 {
        let name = format!("quota_img_{i}.png");
        let target = crate::blob_store::resolve_blob_write_path(&blobs, &name).unwrap();
        let payload = vec![(i as u8).wrapping_add(11); 350 * 1024];
        fs::write(&target, &payload).unwrap();
        let thumb_target = target.with_file_name(format!("quota_img_{i}_thumb.jpg"));
        fs::write(&thumb_target, b"thumb_bytes").unwrap();

        let id = store.add_item(
            ClipKind::Image as u8,
            "",
            &name,
            800,
            600,
            &format!("quota_hash_{i}"),
            "Snip.exe",
            payload.len() as u64,
            0,
            0,
            "",
            "",
        );
        assert!(id > 0);
        img_ids.push(id);
        img_files.push(name);
    }
    assert_eq!(store.toggle_pin(img_ids[0]), Some(true));

    // 启用 1 MB 图片磁盘配额：最老未置顶图片应按 LRU 被淘汰且分桶文件+缩略图一并 unlink，
    // 置顶图 (img_ids[0])、最新图与文本记录全部完好
    let evicted = store.prune_with_image_quota(0, 0, 1);
    assert!(evicted >= 3, "expected >=3 oldest unpinned images evicted, got {}", evicted);

    assert!(store.get_item_json(t1).is_some(), "text item t1 must stay intact");
    assert!(store.get_item_json(t2).is_some(), "text item t2 must stay intact");
    assert!(store.get_item_json(img_ids[0]).is_some(), "pinned oldest image must be exempt from quota");
    assert!(store.get_item_json(img_ids[5]).is_some(), "newest image must survive LRU");
    assert!(store.get_item_json(img_ids[1]).is_none(), "oldest unpinned image #1 must be evicted");

    let evicted_path = crate::blob_store::resolve_blob_read_path(&blobs, &img_files[1]);
    assert!(!evicted_path.exists(), "evicted sharded blob must be unlinked from disk");
    let evicted_thumb = evicted_path.with_file_name("quota_img_1_thumb.jpg");
    assert!(!evicted_thumb.exists(), "evicted thumbnail must be unlinked from disk");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn hybrid_fts_and_offset_paging_perform_fast_on_large_dataset() {
    use std::time::Instant;

    let dir = make_temp_dir("large_scale_fts_perf");
    let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);

    // 批量注入 20,000 条真实语料（含 2 字 CJK、3+ 字代码子串与 2 字 ASCII 回退）
    let mut batch: Vec<(String, String, u64)> = Vec::with_capacity(20_000);
    let base_ts: u64 = 1_760_000_000_000;
    for i in 0..20_000u64 {
        let txt = match i {
            4_321 => "生产环境密钥密码校验脚本 config_prod_2026".to_string(),
            9_876 => "采购订单发票编号 INV-2026-8899 核销完成".to_string(),
            14_500 => "SELECT DocNum FROM OWOR_DETAIL WHERE Status = 'R'".to_string(),
            18_200 => "rare token qx marker in tail".to_string(),
            _ => format!("clipboard history benchmark entry #{i} payload_alpha_beta_gamma"),
        };
        batch.push((txt, "Code.exe".to_string(), base_ts + i * 10));
    }
    let inserted = store.bulk_insert_text_for_bench(&batch);
    assert_eq!(inserted, 20_000);

    // 给一条普通文本添加中文备注，验证 2 字 CJK 搜索同时命中正文与备注且备注高亮靠前
    let note_id = store.add_item(
        ClipKind::Text as u8,
        "https://vault.internal.local/keys",
        "",
        0,
        0,
        "",
        "chrome.exe",
        0,
        0,
        0,
        "",
        "",
    );
    assert!(store.set_item_note(note_id, "关键密码清单"));
    store.flush_durable();
    drop(store);

    // 1. 冷启动重开延迟：SQLite WAL 懒加载应远低于 500ms（典型 < 10ms）
    let t_open = Instant::now();
    let mut reopened = ClipboardStore::open_with_dedup(dir.clone(), true);
    let open_ms = t_open.elapsed().as_millis();
    assert!(open_ms < 500, "cold reopen on 20k SQLite DB took {}ms", open_ms);
    assert!(reopened.stats_json().contains("\"totalCount\":20001"));

    // 2. 深分页查询 offset=15_000, limit=160：应走复合索引且稳定返回 160 条
    let t_page = Instant::now();
    let page_raw = reopened.query_json("", "all", "", 160, 15_000);
    let page_ms = t_page.elapsed().as_millis();
    assert!(page_ms < 500, "deep offset=15000 paging took {}ms", page_ms);
    let page_json = parse_json(&page_raw).unwrap();
    assert_eq!(page_json.get("matched").and_then(|v| v.as_i64()), Some(20_001));
    assert_eq!(page_json.get("items").and_then(|v| v.as_array()).map(|a| a.len()), Some(160));

    // 3. 2 字 CJK 混合 FTS5 搜索（"密码"）：精确命中正文与备注两条，且备注命中优先排前
    let t_cjk = Instant::now();
    let cjk_raw = reopened.query_json("密码", "all", "", 50, 0);
    let cjk_ms = t_cjk.elapsed().as_millis();
    assert!(cjk_ms < 500, "2-char CJK FTS search took {}ms", cjk_ms);
    let cjk_json = parse_json(&cjk_raw).unwrap();
    assert_eq!(cjk_json.get("matched").and_then(|v| v.as_i64()), Some(2));
    let cjk_items = cjk_json.get("items").and_then(|v| v.as_array()).unwrap();
    assert_eq!(cjk_items[0].get("note").and_then(|v| v.as_str()), Some("关键密码清单"));

    // 4. 3+ 字英文/代码不区分大小写任意子串 FTS5 trigram 搜索（"owor"）
    let t_tri = Instant::now();
    let tri_raw = reopened.query_json("owor", "all", "", 50, 0);
    let tri_ms = t_tri.elapsed().as_millis();
    assert!(tri_ms < 500, "trigram substring search took {}ms", tri_ms);
    assert!(tri_raw.contains("OWOR_DETAIL"), "trigram must match OWOR_DETAIL: {}", tri_raw);

    // 5. 2 字 ASCII 线性回退（"qx"）精确命中
    let asc_raw = reopened.query_json("qx", "all", "", 50, 0);
    assert!(asc_raw.contains("rare token qx marker"), "2-char ASCII fallback failed: {}", asc_raw);

    // 6. 单条增量写入性能：20,000+ 行表上写入一条新记录 < 250ms（典型 < 2ms）
    let t_add = Instant::now();
    let new_id = reopened.add_item(
        ClipKind::Text as u8,
        "incremental write on 20k sqlite wal",
        "",
        0,
        0,
        "",
        "Code.exe",
        0,
        0,
        0,
        "",
        "",
    );
    let add_ms = t_add.elapsed().as_millis();
    assert!(new_id > 0);
    assert!(add_ms < 250, "incremental write on 20k rows took {}ms", add_ms);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn migrates_legacy_v5_t3k_to_sqlite_losslessly_and_preserves_backup() {
    let dir = make_temp_dir("legacy_v5_migration");
    let blobs = blobs_dir(&dir);
    fs::create_dir_all(&blobs).unwrap();
    fs::write(blobs.join("legacy_flat.png"), b"\x89PNG\r\n\x1a\nLEGACY_FLAT").unwrap();

    let groups = vec![crate::model::ClipboardGroup {
        id: "g_1".to_string(),
        name: "工作常用".to_string(),
        created_ms: 1000,
    }];
    let entries = vec![
        crate::model::ClipboardEntry {
            id: 10,
            kind: ClipKind::Image,
            text: "Image 100x80".to_string(),
            preview: "Image 100x80".to_string(),
            image_rel_path: "legacy_flat.png".to_string(),
            image_width: 100,
            image_height: 80,
            content_hash: "legacy_hash_10".to_string(),
            source_app: "Snip.exe".to_string(),
            color_hex: String::new(),
            group_id: "g_1".to_string(),
            html_rel_path: String::new(),
            rtf_rel_path: String::new(),
            note: "老版本置顶截图".to_string(),
            byte_size: 19,
            created_ms: 1000,
            updated_ms: 2000,
            pinned: true,
            pin_order: 42,
            copy_count: 3,
            deleted_at_ms: 0,
            source_group_key: "base_v5_key".to_string(),
            search_blob_lower: String::new(),
        },
        crate::model::ClipboardEntry {
            id: 11,
            kind: ClipKind::Text,
            text: "已进回收站的旧条".to_string(),
            preview: "已进回收站的旧条".to_string(),
            image_rel_path: String::new(),
            image_width: 0,
            image_height: 0,
            content_hash: "legacy_hash_11".to_string(),
            source_app: "notepad.exe".to_string(),
            color_hex: String::new(),
            group_id: String::new(),
            html_rel_path: String::new(),
            rtf_rel_path: String::new(),
            note: String::new(),
            byte_size: 24,
            created_ms: 1100,
            updated_ms: 1500,
            pinned: false,
            pin_order: 0,
            copy_count: 1,
            deleted_at_ms: crate::model::now_epoch_ms() as i64,
            source_group_key: String::new(),
            search_blob_lower: String::new(),
        },
    ];
    crate::storage::save_snapshot(&dir, 12, 2, &groups, &entries).unwrap();
    assert!(dir.join("history.t3k").is_file());

    let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);
    assert!(dir.join("history.db").is_file(), "SQLite history.db must be created");
    assert!(!dir.join("history.t3k").exists(), "legacy history.t3k must be moved aside");
    assert!(dir.join("history.t3k.migrated.bak").is_file(), "legacy backup must be preserved");

    let item10 = store.get_item_json(10).expect("entry 10 must migrate losslessly");
    assert!(item10.contains("\"note\":\"老版本置顶截图\""));
    assert!(item10.contains("\"pinOrder\":42"));
    assert!(item10.contains("\"groupId\":\"g_1\""));
    assert!(item10.contains("\"sourceGroupKey\":\"base_v5_key\""));

    let groups_raw = store.list_groups_json();
    assert!(groups_raw.contains("工作常用"));
    let trash_raw = store.query_trash_json("", 0, 20);
    assert!(trash_raw.contains("已进回收站的旧条"));

    let flat_resolved = crate::blob_store::resolve_blob_read_path(&blobs, "legacy_flat.png");
    assert!(flat_resolved.is_file(), "legacy flat blob must remain readable after migration");

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn sharded_blob_write_read_and_legacy_flat_fallback() {
    let dir = make_temp_dir("sharded_blob_rw");
    let blobs = blobs_dir(&dir);
    fs::create_dir_all(&blobs).unwrap();

    // 1. 新文件落盘至 256 分桶子目录 blobs/<xx>/<name>
    let bucket = crate::blob_store::blob_shard_bucket("deadbeef.png");
    assert_eq!(bucket.len(), 2);
    let write_path = crate::blob_store::resolve_blob_write_path(&blobs, "deadbeef.png").unwrap();
    assert!(write_path.to_string_lossy().contains(&bucket));
    fs::write(&write_path, b"sharded_payload").unwrap();
    let thumb_path = write_path.with_file_name("deadbeef_thumb.jpg");
    fs::write(&thumb_path, b"thumb_payload").unwrap();

    let read_sharded = crate::blob_store::resolve_blob_read_path(&blobs, "deadbeef.png");
    assert_eq!(read_sharded, write_path);

    // 2. 精准清理同时移除分桶主文件与缩略图并返回释放字节数
    let freed = crate::blob_store::remove_blob_and_thumb_exact(&blobs, "deadbeef.png");
    assert!(freed >= (b"sharded_payload".len() + b"thumb_payload".len()) as u64);
    assert!(!write_path.exists() && !thumb_path.exists());

    // 3. 存量扁平 blobs/<name> 透明兼容回退
    let legacy_flat = blobs.join("old_flat_img.png");
    fs::write(&legacy_flat, b"flat_bytes").unwrap();
    let read_flat = crate::blob_store::resolve_blob_read_path(&blobs, "old_flat_img.png");
    assert_eq!(read_flat, legacy_flat);

    let _ = fs::remove_dir_all(&dir);
}

#[test]
fn resolve_html_files_by_ids_batches_rich_text_lookups_while_keeping_query_json_lean() {
    let dir = make_temp_dir("batch_resolve_html_files");
    let mut store = ClipboardStore::open_with_dedup(dir.clone(), true);

    let id1 = store.add_item(
        ClipKind::Text as u8,
        "Hello rich clipboard 1",
        "",
        0,
        0,
        "",
        "chrome.exe",
        22,
        0,
        0,
        "a88c93c771d9f4b164a727b685bd8d24.html",
        "",
    );
    let id2 = store.add_item(
        ClipKind::Text as u8,
        "Plain clipboard 2",
        "",
        0,
        0,
        "",
        "notepad.exe",
        17,
        0,
        0,
        "",
        "",
    );
    let id3 = store.add_item(
        ClipKind::Text as u8,
        "Hello rich clipboard 3",
        "",
        0,
        0,
        "",
        "msedge.exe",
        22,
        0,
        0,
        "b99d04d882e0a5c275b838c796ce9e35.html",
        "",
    );

    let snap = store.query_json("", "all", "", 20, 0);
    assert!(snap.contains("\"hasRichText\":true"));
    assert!(!snap.contains("\"htmlFile\""));

    let resolved = store.resolve_html_files_by_ids(&[id1, id2, id3]);
    assert_eq!(resolved.len(), 2);
    assert_eq!(
        resolved.get(&id1).map(String::as_str),
        Some("a88c93c771d9f4b164a727b685bd8d24.html")
    );
    assert!(!resolved.contains_key(&id2));
    assert_eq!(
        resolved.get(&id3).map(String::as_str),
        Some("b99d04d882e0a5c275b838c796ce9e35.html")
    );

    let _ = fs::remove_dir_all(&dir);
}
