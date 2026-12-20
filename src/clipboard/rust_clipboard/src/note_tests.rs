// ─────────────────────────────────────────────────────────────────────────────
// note_tests.rs — 剪贴板自定义备注：持久化、v1 向后兼容、检索提权与载荷零污染测试
// ─────────────────────────────────────────────────────────────────────────────

use crate::model::{normalize_note, ClipKind};
use crate::store::ClipboardStore;
use std::fs;
use std::time::{SystemTime, UNIX_EPOCH};

fn temp_note_test_dir(tag: &str) -> std::path::PathBuf {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    std::env::temp_dir().join(format!(
        "t3k_clip_note_{}_{}_{}",
        tag,
        std::process::id(),
        nanos
    ))
}

#[test]
fn note_persists_across_reopen_boosts_search_and_never_mutates_payload() {
    let dir = temp_note_test_dir("persist_boost");
    let _ = fs::remove_dir_all(&dir);

    let id_body: u64;
    let id_note: u64;
    {
        let mut store = ClipboardStore::open(dir.clone());
        id_body = store.add_item(
            ClipKind::Text as u8,
            "2026 Q4 发票对账汇总表格正文",
            "",
            0,
            0,
            "hash_body_1",
            "excel.exe",
            48,
            100,
            30,
            "",
            "",
        );
        id_note = store.add_item(
            ClipKind::Image as u8,
            "Image 1920x1080",
            "img_1.png",
            1920,
            1080,
            "hash_img_1",
            "Tools3000.exe",
            4096,
            100,
            30,
            "",
            "",
        );
        assert!(store.set_item_note(id_note, "  客户A\n\t发票   凭证  "));
        let item_json = store.get_item_json(id_note).unwrap();
        assert!(item_json.contains("\"note\":\"客户A 发票 凭证\""), "json={}", item_json);
        // 粘贴原载荷 text 绝不被备注污染
        assert!(item_json.contains("\"text\":\"Image 1920x1080\""), "json={}", item_json);

        // 搜索「发票」：备注命中的 id_note 应提权排在仅正文命中的 id_body 之前
        let list_json = store.query_json("发票", "all", "", 10, 0);
        let pos_note = list_json.find(&format!("\"id\":{}", id_note)).unwrap();
        let pos_body = list_json.find(&format!("\"id\":{}", id_body)).unwrap();
        assert!(
            pos_note < pos_body,
            "note match should rank ahead of body match: {}",
            list_json
        );
        store.flush_durable();
    }

    // 重开后 v2 快照完整恢复备注，且支持按 content_hash 同步更新
    {
        let mut store = ClipboardStore::open(dir.clone());
        let item_json = store.get_item_json(id_note).unwrap();
        assert!(item_json.contains("\"note\":\"客户A 发票 凭证\""), "reopened={}", item_json);
        assert_eq!(store.set_note_by_content_hash("hash_img_1", "设计终稿"), 1);
        let updated = store.get_item_json(id_note).unwrap();
        assert!(updated.contains("\"note\":\"设计终稿\""), "updated={}", updated);
    }

    // normalize_note 严格折叠换行并按字符数截断不劈断 UTF-8
    let long = "中".repeat(150);
    assert_eq!(normalize_note(&long).chars().count(), crate::model::MAX_NOTE_CHARS);

    let _ = fs::remove_dir_all(&dir);
}
