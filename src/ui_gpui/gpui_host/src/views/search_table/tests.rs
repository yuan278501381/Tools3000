#[cfg(test)]
mod cases {
use super::super::*;
use crate::views::search_view::ContentSnippet;
use std::time::{Duration, Instant};

#[allow(clippy::too_many_arguments)]
fn mock_hit(
    name: &str,
    parent_dir: &str,
    is_dir: bool,
    result_type: &str,
    size_bytes: u64,
    last_write_time: u64,
    creation_time: u64,
    ext_label: &str,
    run_count: u64,
    top_hit_pinned: bool,
) -> SearchHit {
    SearchHit {
        name: name.into(),
        path: if parent_dir.is_empty() {
            name.into()
        } else {
            format!("{parent_dir}\\{name}")
        },
        parent_dir: parent_dir.into(),
        is_dir,
        size_bytes,
        last_write_time,
        creation_time,
        last_access_time: last_write_time,
        modified_label: if last_write_time > 0 { "2026-04-05 03:49".into() } else { "—".into() },
        created_label: if creation_time > 0 { "2026-04-04 22:28".into() } else { "—".into() },
        accessed_label: if last_write_time > 0 { "2026-04-05 09:00".into() } else { "—".into() },
        attributes: if is_dir { 0x10 } else { 0x20 },
        category: if is_dir { "folder" } else { "document" },
        result_type: result_type.into(),
        ext_label: ext_label.into(),
        browser_source: None,
        bookmark_folder: None,
        command_hint: None,
        icon_hint: None,
        is_system_setting: false,
        run_count,
        top_hit_pinned,
        pinned_keyword_match: false,
        matched_keyword: None,
        launch_args: None,
        match_rank: 0,
        content_relevance_tier: None,
        content_relevance_score: 0.0,
        snippets: Vec::new(),
        icon_cache_key: format!("ext:{ext_label}"),
        icon_ext: ext_label.to_ascii_lowercase(),
        icon_request_path: None,
    }
}

#[test]
fn default_seven_columns_contract_includes_extension_run_count_and_protects_name() {
    let mut cfg = SearchColumnsConfig::default();
    assert_eq!(cfg.visible, default_visible_col_ids());
    assert_eq!(cfg.visible.len(), 7);
    assert!(cfg.is_visible(SearchColumn::RunCount));
    assert!(cfg.is_visible(SearchColumn::DateCreated));
    assert!(cfg.is_visible(SearchColumn::Extension));
    assert!(SearchColumn::RunCount.spec().min_width >= 88.0);
    assert!(!cfg.toggle_column(SearchColumn::Name));
    assert!(cfg.toggle_col(&TableColId::Extended("dimensions".into())));
    assert!(cfg.is_col_visible(&TableColId::Extended("dimensions".into())));
}

#[test]
fn column_reorder_moves_cleanly_preserves_custom_order_on_toggle_and_persists() {
    let mut cfg = SearchColumnsConfig::default();
    let ext = TableColId::Builtin(SearchColumn::Extension);
    let size = TableColId::Builtin(SearchColumn::Size);
    assert!(cfg.reorder_col(&ext, 1));
    assert_eq!(cfg.visible[0], TableColId::Builtin(SearchColumn::Name));
    assert_eq!(cfg.visible[1], ext);
    assert!(!cfg.reorder_col(&ext, 1));
    assert!(!cfg.reorder_col(&ext, 2));
    assert!(cfg.reorder_col(&size, cfg.visible.len()));
    assert_eq!(cfg.visible.last(), Some(&size));
    assert!(cfg.toggle_column(SearchColumn::Type));
    assert_eq!(cfg.visible[1], ext);

    let saved = cfg.to_json_string();
    let reloaded = SearchColumnsConfig::from_json_str(&saved);
    assert_eq!(reloaded.visible, cfg.visible);

    let edges = [0.0f32, 200.0, 400.0, 500.0];
    assert_eq!(compute_reorder_target_slot(-10.0, &edges), 0);
    assert_eq!(compute_reorder_target_slot(99.0, &edges), 0);
    assert_eq!(compute_reorder_target_slot(101.0, &edges), 1);
    assert_eq!(compute_reorder_target_slot(301.0, &edges), 2);
    assert_eq!(compute_reorder_target_slot(451.0, &edges), 3);
}

#[test]
fn columns_config_json_migrates_v1_and_v2_to_v3_with_extension_and_extended_props() {
    let legacy_v2 = r#"{
        "version": 2,
        "visible": ["name", "size", "path", "runCount", "modified", "created"],
        "widths": { "path": 420.0 },
        "autoFit": false
    }"#;
    let migrated_v2 = SearchColumnsConfig::from_json_str(legacy_v2);
    assert!(migrated_v2.is_visible(SearchColumn::Extension));
    assert_eq!(migrated_v2.visible[1], TableColId::Builtin(SearchColumn::Size));
    assert_eq!(migrated_v2.visible[2], TableColId::Builtin(SearchColumn::Path));

    let with_ext = r#"{
        "version": 3,
        "visible": ["name", "dimensions", "System.Photo.Flash"],
        "widths": { "dimensions": 150.0 },
        "autoFit": false
    }"#;
    let parsed = SearchColumnsConfig::from_json_str(with_ext);
    assert!(parsed.is_col_visible(&TableColId::Extended("dimensions".into())));
    assert!(parsed.is_col_visible(&TableColId::Extended("System.Photo.Flash".into())));
    assert_eq!(
        parsed.active_backend_property_ids(),
        vec!["dimensions".to_string(), "System.Photo.Flash".to_string()]
    );
}

#[test]
fn manual_path_drag_shrink_moves_right_edge_1_to_1_without_cancellation() {
    let mut cfg = SearchColumnsConfig::default();
    let initial = compute_resolved_column_widths(&cfg, 1280.0);
    assert!(!initial.overflows_x);
    for (c, w) in &initial.columns {
        cfg.set_col_width(c.clone(), *w);
    }
    let path_id = TableColId::Builtin(SearchColumn::Path);
    let name_id = TableColId::Builtin(SearchColumn::Name);
    let orig_name_w = cfg.width_for_col(&name_id);
    let orig_path_w = cfg.width_for_col(&path_id);

    cfg.auto_fit = false;
    cfg.set_col_width(path_id.clone(), orig_path_w - 120.0);
    let shrunk = compute_resolved_column_widths(&cfg, 1280.0);
    let new_name_w = shrunk.columns.iter().find(|(c, _)| c == &name_id).unwrap().1;
    let new_path_w = shrunk.columns.iter().find(|(c, _)| c == &path_id).unwrap().1;
    assert!((new_name_w - orig_name_w).abs() < 1.5);
    assert!((new_path_w - (orig_path_w - 120.0)).abs() < 1.5);
}

#[test]
fn sort_hits_supports_run_count_and_extended_properties_with_pinned_guard() {
    let mut hits = vec![
        mock_hit("pinned.exe", "C:\\Apps", false, "app", 0, 100, 100, "APP", 1, true),
        mock_hit("beta.txt", "D:\\Z", false, "file", 200, 300, 100, "TXT", 2, false),
        mock_hit("alpha.rs", "D:\\A", false, "file", 5000, 200, 400, "RS", 18, false),
        mock_hit("docs", "D:\\M", true, "file", 0, 500, 200, "DIR", 7, false),
    ];
    let cache = ViewportPropertyCache::default();
    sort_hits_by_field(&mut hits, "runCount", "desc", &cache);
    assert_eq!(hits[0].name, "pinned.exe");
    assert_eq!(hits[1].name, "alpha.rs");
    assert_eq!(hits[2].name, "docs");
    assert_eq!(hits[3].name, "beta.txt");
}

#[test]
fn recycle_preserves_physical_page_offsets_and_hides_stale_hits() {
    let hits: Vec<_> = (0..130).map(|i| mock_hit(&format!("test{i}.txt"), r"C:\t3k-test-unavailable", false, "file", 0,0,0,"TXT",0,false)).collect();
    let mut vp = VirtualViewportStore::default();
    vp.install_open(1, "name".into(), 130, vec![], hits[..128].to_vec());
    vp.hide_recycled(&HashSet::from([hits[0].path.clone(),hits[127].path.clone()]));
    assert_eq!(vp.total_len(),128);
    assert_eq!(vp.get(0).unwrap().name, "test1.txt");
    assert!(vp.missing_pages_for_range(126..128).contains(&1));
    vp.insert_page(1,hits[128..].to_vec());
    assert_eq!(vp.get(126).unwrap().name, "test128.txt");
    assert_eq!(vp.collect_sample_hits(200).len(),128);
    vp.install_open(2,"name".into(),130,vec![],hits[..128].to_vec());
    assert_eq!(vp.total_len(),128);
    let refreshed = hits[1..127].iter().chain(&hits[128..]).cloned().collect();
    vp.install_open(3,"name".into(),128,vec![],refreshed);
    assert_eq!(vp.total_len(),128);
}

#[test]
fn short_tail_page_tightens_service_total_preventing_permanent_skeletons() {
    let mut vp = VirtualViewportStore::default();
    let page0 = (0..VIEWPORT_PAGE_SIZE)
        .map(|i| mock_hit(&format!("f{i}.txt"), "D:\\A", false, "file", 10, 100, 100, "TXT", 0, false))
        .collect();
    vp.install_open(99, "direct_chunked".into(), 200, Vec::new(), page0);
    let tail_items: Vec<SearchHit> = (0..61)
        .map(|i| mock_hit(&format!("t{i}.txt"), "D:\\Z", false, "file", 10, 100, 100, "TXT", 0, false))
        .collect();
    vp.insert_page(1, tail_items);
    assert_eq!(vp.service_total, 189);
    assert_eq!(vp.total_len(), 189);
    assert!(vp.get(188).is_some());
    assert!(vp.get(189).is_none());
}

#[test]
fn var_vscroll_metrics_handle_multi_line_snippet_cards_without_clipping() {
    let mut prefix = vec![0.0f64];
    for i in 0..50usize {
        let extra = snippet_card_extra_height((i % 3) + 1);
        prefix.push(prefix.last().unwrap() + (38.0 + extra) as f64);
    }
    let m = compute_var_vscroll_metrics(&prefix, 480.0, 900.0);
    assert!(m.scrollable);
    assert!(m.first_row > 0 && m.visible_end <= 50);
    assert!(m.thumb_h >= 32.0);
    let m_end = compute_var_vscroll_metrics(&prefix, 480.0, 999999.0);
    assert_eq!(m_end.visible_end, 50);
    assert_eq!(m_end.clamped_px, m_end.max_scroll_px);
}

#[test]
fn vscroll_f64_metrics_stay_subpixel_exact_at_50_million_rows() {
    let total = 50_000_000usize;
    let m = compute_vscroll_metrics(total, 540.0, 38.0, 49_999_980.5);
    assert!(m.scrollable);
    assert_eq!(m.first_row, 49_999_980);
    assert!((m.sub_row_px - 19.0).abs() < 0.01);
    // 540 - 2*TABLE_BODY_PAD_Y(4) = 532 => 532/38 = 14.0 行，+2 缓冲行 = 16 行
    assert!((m.viewport_rows - 14.0).abs() < 1e-6);
    assert_eq!(m.visible_end, 49_999_996);
    let m_end = compute_vscroll_metrics(total, 540.0, 38.0, total as f64);
    assert_eq!(m_end.visible_end, total);
    let mut long_hit = mock_hit("a.txt", "D:\\X", false, "file", 10, 1, 1, "TXT", 0, false);
    long_hit.snippets.push(ContentSnippet { line_number: 6, line_content: "EXPIRATION=99991231".into() });
    assert!(snippet_card_extra_height(long_hit.snippets.len()) > 30.0);
}

#[test]
fn offline_install_open_slices_over_one_page_and_never_leaves_blank_tail() {
    let mut vp = VirtualViewportStore::default();
    let all_200: Vec<SearchHit> = (0..200)
        .map(|i| mock_hit(&format!("bm_{i}.html"), "书签栏", false, "bookmark", 0, 100, 100, "EDGE", 0, false))
        .collect();
    vp.install_open(0, "local_only".into(), 200, Vec::new(), all_200);
    assert_eq!(vp.total_len(), 200);
    assert_eq!(vp.get(0).map(|h| h.name.as_str()), Some("bm_0.html"));
    assert_eq!(vp.get(127).map(|h| h.name.as_str()), Some("bm_127.html"));
    assert_eq!(vp.get(128).map(|h| h.name.as_str()), Some("bm_128.html"));
    assert_eq!(vp.get(199).map(|h| h.name.as_str()), Some("bm_199.html"));
    assert!(vp.missing_pages_for_range(128..200).is_empty());
}

#[test]
fn insert_page_rejects_empty_non_tail_and_prioritizes_visible_pages_with_inflight_expiry() {
    let mut vp = VirtualViewportStore::default();
    let page0: Vec<SearchHit> = (0..VIEWPORT_PAGE_SIZE)
        .map(|i| mock_hit(&format!("d{i}.docx"), "D:\\Docs", false, "file", 1024, 100, 100, "DOCX", 0, false))
        .collect();
    vp.install_open(77, "compact_sorted_4b".into(), 5000, Vec::new(), page0);

    // 1. 非尾页异常返回空 Vec：绝不缓存空 Vec，且提示调用方自愈重开
    let outcome = vp.insert_page(10, Vec::new());
    assert_eq!(outcome, ViewportPageInsertOutcome::UnexpectedEmptyNonTail);
    assert!(!vp.pages.contains_key(&10));
    assert_eq!(vp.service_total, 5000);

    // 2. 缺失页规划严格优先可视页，再预取邻页
    let missing = vp.missing_pages_for_range(1280..1320); // page 10 visible, prefetch 9 & 11
    assert!(!missing.is_empty());
    assert_eq!(missing[0], 10);

    // 3. 在途页超时自动回收
    let now = Instant::now();
    let old = now - Duration::from_secs(10);
    vp.pages_in_flight.insert(10, old);
    vp.prune_expired_in_flight(now);
    assert!(!vp.pages_in_flight.contains_key(&10));

    // 4. 自愈重开冷却期内防风暴，过期后可重新触发
    assert!(vp.try_claim_stale_reopen(now));
    assert!(!vp.try_claim_stale_reopen(now + Duration::from_millis(300)));
    assert!(vp.try_claim_stale_reopen(now + Duration::from_secs(2)));
}

#[test]
fn vscroll_thumb_kisses_track_bottom_without_floating_and_abs_drag_tracks_1_to_1() {
    let track_h = 620.0f32;
    let stride = table_row_stride("standard");
    assert!((stride - 40.0).abs() < 1e-3);

    let top_m = compute_vscroll_metrics(1772, track_h, stride, 0.0);
    assert!((top_m.thumb_top - VSCROLL_TRACK_EDGE_PAD).abs() < 1e-3);

    let end_m = compute_vscroll_metrics(1772, track_h, stride, 999999.0);
    let bottom_edge = end_m.thumb_top + end_m.thumb_h;
    assert!(
        (bottom_edge - (track_h - VSCROLL_TRACK_EDGE_PAD)).abs() < 0.01,
        "thumb bottom {bottom_edge} must kiss track bottom {}",
        track_h - VSCROLL_TRACK_EDGE_PAD
    );

    // 绝对坐标映射：按下瞬间 0 跳动，拖至底部严格到 1.0，拖至顶部严格到 0.0
    let track_origin = 140.0f32;
    let usable_origin = track_origin + VSCROLL_TRACK_EDGE_PAD;
    let usable_len = track_h - VSCROLL_TRACK_EDGE_PAD * 2.0;
    let mid_m = compute_vscroll_metrics(1772, track_h, stride, end_m.max_top_row * 0.4);
    let grab_offset = mid_m.thumb_h * 0.35;
    let press_y = track_origin + mid_m.thumb_top + grab_offset;
    let r0 = compute_abs_scroll_ratio(press_y, usable_origin, usable_len, mid_m.thumb_h, grab_offset);
    assert!((r0 - 0.4).abs() < 1e-4, "zero jump on press: got {r0}");
    let r_top = compute_abs_scroll_ratio(track_origin - 80.0, usable_origin, usable_len, mid_m.thumb_h, grab_offset);
    assert_eq!(r_top, 0.0);
    let r_bot = compute_abs_scroll_ratio(track_origin + track_h + 120.0, usable_origin, usable_len, mid_m.thumb_h, grab_offset);
    assert_eq!(r_bot, 1.0);

    // 变高全文卡片滑块同样严格贴顶/贴底，绝不悬空
    let mut prefix = vec![0.0f64];
    for i in 0..132usize {
        prefix.push(prefix.last().unwrap() + (stride + snippet_card_extra_height((i % 3) + 1)) as f64);
    }
    let vm_end = compute_var_vscroll_metrics(&prefix, track_h, 999_999.0);
    assert!(
        ((vm_end.thumb_top + vm_end.thumb_h) - (track_h - VSCROLL_TRACK_EDGE_PAD)).abs() < 0.01
    );
}

#[test]
fn viewport_deduplicates_service_page_rows_already_shown_in_pinned_prefix() {
    let mut vp = VirtualViewportStore::default();
    let mut pinned_shortcut = mock_hit(
        "VSCode.lnk",
        "C:\\Users\\Demo\\Desktop",
        false,
        "shortcut",
        1024,
        100,
        100,
        "LNK",
        2,
        true,
    );
    pinned_shortcut.path = "C:\\Users\\Demo\\Desktop\\VSCode.lnk".into();

    // 服务端第 0 页同时返回了同路径（大小写/斜杠有差异）的 MFT 条目以及另一个独立文件
    let mut dup_mft = mock_hit(
        "VSCode.lnk",
        "c:/users/demo/desktop",
        false,
        "file",
        1024,
        100,
        100,
        "LNK",
        0,
        false,
    );
    dup_mft.path = "c:/users/demo/desktop/vscode.lnk".into();
    let mut other_file = mock_hit(
        "notes.txt",
        "C:\\Users\\Demo\\Desktop",
        false,
        "file",
        512,
        100,
        100,
        "TXT",
        0,
        false,
    );
    other_file.path = "C:\\Users\\Demo\\Desktop\\notes.txt".into();

    vp.install_open(
        99,
        "sorted_4b".into(),
        2,
        vec![pinned_shortcut],
        vec![dup_mft, other_file],
    );
    // 1 条置顶 + 2 条服务端 - 1 条路径重复 = 2 条可见，绝不双条展示
    assert_eq!(vp.total_len(), 2);
    assert_eq!(vp.get(0).map(|h| h.result_type.as_str()), Some("shortcut"));
    assert_eq!(vp.get(1).map(|h| h.name.as_str()), Some("notes.txt"));
    assert!(vp.get(2).is_none());
}

#[test]
fn path_column_double_click_reveal_policy_filters_virtual_items_and_preserves_selection() {
    let file_hit = mock_hit("report.pdf", r"D:\Work\Reports", false, "file", 4096, 100, 100, "PDF", 1, false);
    assert!(can_reveal_hit_in_folder(&file_hit));

    let dir_hit = mock_hit("Reports", r"D:\Work", true, "file", 0, 100, 100, "DIR", 0, false);
    assert!(can_reveal_hit_in_folder(&dir_hit));

    let shortcut_hit = mock_hit("Code.lnk", r"C:\Users\Demo\Desktop", false, "shortcut", 1024, 100, 100, "LNK", 2, false);
    assert!(can_reveal_hit_in_folder(&shortcut_hit));

    let desktop_app = mock_hit("notepad.exe", r"C:\Windows\System32", false, "app", 2048, 100, 100, "EXE", 3, false);
    assert!(can_reveal_hit_in_folder(&desktop_app));

    let mut uwp_app = mock_hit("Calculator", "", false, "app", 0, 0, 0, "APP", 0, false);
    uwp_app.path = r"shell:AppsFolder\Microsoft.WindowsCalculator_8wekyb3d8bbwe!App".into();
    assert!(!can_reveal_hit_in_folder(&uwp_app));

    let mut bookmark = mock_hit("GitHub", "https://github.com", false, "bookmark", 0, 0, 0, "URL", 0, false);
    bookmark.path = "https://github.com".into();
    assert!(!can_reveal_hit_in_folder(&bookmark));

    let mut command = mock_hit("Display Settings", "ms-settings:display", false, "command", 0, 0, 0, "CMD", 0, false);
    command.path = "ms-settings:display".into();
    assert!(!can_reveal_hit_in_folder(&command));

    let mut calc = mock_hit("= 42", "", false, "calculator", 0, 0, 0, "", 0, false);
    calc.path = "42".into();
    assert!(!can_reveal_hit_in_folder(&calc));

    // 仅无修饰键双击触发目录定位，单击与 Ctrl/Shift 多选必须放行冒泡给行级
    assert!(!should_reveal_on_path_cell_left_down(1, false, false));
    assert!(should_reveal_on_path_cell_left_down(2, false, false));
    assert!(should_reveal_on_path_cell_left_down(3, false, false));
    assert!(!should_reveal_on_path_cell_left_down(2, true, false));
    assert!(!should_reveal_on_path_cell_left_down(2, false, true));
}
}
