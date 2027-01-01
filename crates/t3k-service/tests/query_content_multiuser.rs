//! 22 过滤器与 7 宏解析、ReDoS 免疫、多用户并发 RDP 分桶隔离（根治 4 处串台隐患）、
//! 内容搜索 SIMD 核、毒丸熔断、零 COM 安全跳过、T3IF/T3OK 帧与防侧信道重复文件测试。

use std::fs;
use std::io::Write;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::thread;
use std::time::{Instant, SystemTime, UNIX_EPOCH};

use flate2::Compression;
use flate2::write::{DeflateEncoder, ZlibEncoder};
use t3k_service::content::extractors::{
    ContentFormatFilter, ContentSearchEngine, OLE2_MAGIC, decode_plain_text_bytes,
    extract_dxf_text_from_bytes, extract_pdf_text_from_bytes, extract_zip_xml_text_from_bytes,
    match_text_with_rust_simd_kernel, should_skip_encrypted_ooxml_without_com,
    should_skip_pdf_without_com,
};
use t3k_service::content::ifilter_runner::{
    DEFAULT_IFILTER_WORKER_TIMEOUT_MS, IFILTER_PROTOCOL_MAGIC_REQ, IFILTER_PROTOCOL_MAGIC_RESP,
    IFILTER_STATUS_OK, IFilterWorkerRequestHeader, IFilterWorkerResponseHeader,
    encode_worker_request_frame, encode_worker_response_frame, is_inside_ifilter_worker_process,
    parse_worker_response_frame,
};
use t3k_service::content::policy::{
    ContentCandidateLane, ContentSnippet, HeavyFormatBulkhead, SlowFileCircuitBreaker,
    assess_content_relevance, classify_content_candidate_lane,
};
use t3k_service::content::text_cache::ContentTextCache;
use t3k_service::index::mft_usn::VolumeIndex;
use t3k_service::index::store::{FileRecordInit, SearchResultItem};
use t3k_service::index::volume_mount::VolumeDescriptor;
use t3k_service::ipc::auth::{PipeClientAuthSession, is_path_allowed_for_client};
use t3k_service::query::cancellation::QueryEpochRegistry;
use t3k_service::query::duplicate::filter_duplicates_with_acl_guard;
use t3k_service::query::expression::{
    CATEGORY_MACROS, SearchDuplicateMode, SearchExpression, SearchParseOptions,
    compute_path_depth, normalize_fullwidth_colon,
};
use t3k_service::query::history::{
    HistoryRegistry, format_run_history_csv, format_search_history_csv, parse_run_history_csv,
    parse_search_history_csv,
};
use t3k_service::query::viewport::{
    CompactSlotRef64, ViewportSessionStore, ViewportSortField,
};
use t3k_service::win_utils::is_cloud_placeholder_attrs;
use windows::Win32::Storage::FileSystem::{
    FILE_ATTRIBUTE_OFFLINE, FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS,
};

struct TempDirGuard {
    path: PathBuf,
}

impl TempDirGuard {
    fn new(tag: &str) -> Self {
        let ts = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .map(|d| d.as_nanos())
            .unwrap_or(0);
        let path = std::env::temp_dir().join(format!(
            "t3k_svc_qcm_{tag}_{}_{ts}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create temp test dir");
        Self { path }
    }

    fn path(&self) -> &Path {
        &self.path
    }
}

impl Drop for TempDirGuard {
    fn drop(&mut self) {
        let _ = fs::remove_dir_all(&self.path);
    }
}

fn make_item(path: &str, is_dir: bool, size: u64, ctime: u64, mtime: u64) -> SearchResultItem {
    let name = path
        .rsplit(['\\', '/'])
        .next()
        .unwrap_or(path)
        .to_string();
    SearchResultItem {
        frn: 1,
        file_name: name,
        full_path: path.to_string(),
        is_directory: is_dir,
        file_size: size,
        creation_time: ctime,
        last_write_time: mtime,
        last_access_time: mtime,
        file_attributes: if is_dir { 0x10 } else { 0x20 },
        path_tier: 1,
        folder_priority: 0,
        match_rank: 0,
    }
}

#[test]
fn expression_22_filters_7_macros_fullwidth_colon_and_redos_immunity() {
    assert_eq!(CATEGORY_MACROS.len(), 7);
    assert_eq!(normalize_fullwidth_colon("ext：rs"), "ext:rs");
    assert_eq!(compute_path_depth(r"C:\A\B\file.txt"), 3);

    let opts = SearchParseOptions::default();
    let rs_file = make_item(r"C:\Work\Alpha\main_engine.rs", false, 4096, 133_500_000_000_000_000, 133_800_000_000_000_000);
    let pdf_file = make_item(r"D:\Docs\财务报告.pdf", false, 20 * 1024 * 1024, 133_500_000_000_000_000, 133_800_000_000_000_000);
    let empty_dir_tmp = TempDirGuard::new("empty_dir");
    let empty_dir = make_item(&empty_dir_tmp.path().to_string_lossy(), true, 0, 0, 0);

    // 1. file: / folder: / ext: / path: / parent: / drive: (c:)
    assert!(SearchExpression::parse("file:main", opts).matches_item(&rs_file, Some('C')));
    assert!(!SearchExpression::parse("folder:main", opts).matches_item(&rs_file, Some('C')));
    assert!(SearchExpression::parse("ext:rs;toml", opts).matches_item(&rs_file, Some('C')));
    assert!(SearchExpression::parse("ext：pdf", opts).matches_item(&pdf_file, Some('D')));
    assert!(SearchExpression::parse("path:work\\alpha", opts).matches_item(&rs_file, Some('C')));
    assert!(SearchExpression::parse(r"parent:C:\Work\Alpha", opts).matches_item(&rs_file, Some('C')));
    assert!(!SearchExpression::parse(r"parent:C:\Work", opts).matches_item(&rs_file, Some('C')));
    assert!(SearchExpression::parse("c: main", opts).matches_item(&rs_file, Some('C')));
    assert!(!SearchExpression::parse("d: main", opts).matches_item(&rs_file, Some('C')));

    // 2. exact: / ww: / startwith: / endwith: / case: / pinyin: / nopy:
    assert!(SearchExpression::parse("exact:main_engine.rs", opts).matches_item(&rs_file, Some('C')));
    assert!(!SearchExpression::parse("exact:main_engine", opts).matches_item(&rs_file, Some('C')));
    assert!(SearchExpression::parse("ww:engine", opts).matches_item(&make_item(r"C:\my-engine.rs", false, 10, 0, 0), Some('C')));
    assert!(!SearchExpression::parse("ww:engine", opts).matches_item(&make_item(r"C:\myengine.rs", false, 10, 0, 0), Some('C')));
    assert!(SearchExpression::parse("startwith:main_", opts).matches_item(&rs_file, Some('C')));
    assert!(SearchExpression::parse("endwith:engine", opts).matches_item(&rs_file, Some('C')));
    assert!(SearchExpression::parse("case:Alpha", opts).matches_item(&make_item(r"C:\Alpha.txt", false, 10, 0, 0), Some('C')));
    assert!(!SearchExpression::parse("case:Alpha", opts).matches_item(&make_item(r"C:\alpha.txt", false, 10, 0, 0), Some('C')));
    assert!(SearchExpression::parse("pinyin:bg", opts).matches_item(&pdf_file, Some('D')));
    assert!(!SearchExpression::parse("nopy:bg", opts).matches_item(&pdf_file, Some('D')));

    // 3. size: / dm: / dc: / empty: / len: / depth:
    assert!(SearchExpression::parse("size:>10mb", opts).matches_item(&pdf_file, Some('D')));
    assert!(!SearchExpression::parse("size:>10mb", opts).matches_item(&rs_file, Some('C')));
    assert!(SearchExpression::parse("size:1kb..8kb", opts).matches_item(&rs_file, Some('C')));
    assert!(SearchExpression::parse("dm:>=2020-01-01", opts).matches_item(&rs_file, Some('C')));
    assert!(SearchExpression::parse("dc:>=2020-01-01", opts).matches_item(&rs_file, Some('C')));
    assert!(SearchExpression::parse("empty:", opts).matches_item(&empty_dir, Some('C')));
    assert!(SearchExpression::parse("len:10..20", opts).matches_item(&rs_file, Some('C')));
    assert!(SearchExpression::parse("depth:3", opts).matches_item(&rs_file, Some('C')));

    // 4. 7 大分类宏 (doc / pic / video / audio / archive / code / lnk)
    assert!(SearchExpression::parse("doc:", opts).matches_item(&pdf_file, Some('D')));
    assert!(SearchExpression::parse("code:", opts).matches_item(&rs_file, Some('C')));
    assert!(SearchExpression::parse("pic:", opts).matches_item(&make_item(r"C:\a.png", false, 1, 0, 0), Some('C')));
    assert!(SearchExpression::parse("video:", opts).matches_item(&make_item(r"C:\a.mp4", false, 1, 0, 0), Some('C')));
    assert!(SearchExpression::parse("audio:", opts).matches_item(&make_item(r"C:\a.flac", false, 1, 0, 0), Some('C')));
    assert!(SearchExpression::parse("archive:", opts).matches_item(&make_item(r"C:\a.7z", false, 1, 0, 0), Some('C')));
    assert!(SearchExpression::parse("lnk:", opts).matches_item(&make_item(r"C:\a.lnk", false, 1, 0, 0), Some('C')));

    // 5. content: / dupe: / sizedupe: / `!` 取反 / `|` OR / `<...>` 分组
    let c_expr = SearchExpression::parse(r#"ext:rs content:"hello world""#, opts);
    assert!(c_expr.has_content_filter());
    assert_eq!(c_expr.content_terms(), &["hello world"]);

    assert_eq!(
        SearchExpression::parse("dupe: ext:pdf", opts).duplicate_mode(),
        SearchDuplicateMode::FileName
    );
    assert_eq!(
        SearchExpression::parse("sizedupe: size:>1mb", opts).duplicate_mode(),
        SearchDuplicateMode::FileSize
    );
    assert!(SearchExpression::parse("<ext:rs | ext:pdf> !财务", opts).matches_item(&rs_file, Some('C')));
    assert!(!SearchExpression::parse("<ext:rs | ext:pdf> !财务", opts).matches_item(&pdf_file, Some('D')));

    // 6. regex: Thompson NFA 线性时间 O(N) 免疫 ReDoS 攻击
    let evil_expr = SearchExpression::parse("regex:^(a+)+$", opts);
    let evil_name = format!("{}{}", "a".repeat(80), "!");
    let evil_item = make_item(&format!(r"C:\{evil_name}"), false, 1, 0, 0);
    let t0 = Instant::now();
    let matched = evil_expr.matches_item(&evil_item, Some('C'));
    let elapsed_ms = t0.elapsed().as_millis();
    assert!(!matched);
    assert!(
        elapsed_ms < 50,
        "Thompson NFA regex must stay linear-time (<50ms), took {elapsed_ms}ms"
    );
}

#[test]
fn multiuser_rdp_isolation_viewport_epoch_and_history_zero_crosstalk() {
    let sid_a = "S-1-5-21-1000-2000-3000-1001";
    let sid_b = "S-1-5-21-1000-2000-3000-1002";

    // === 隐患 1 根治：ViewportSessionStore 按 client_sid 分桶 + 并发 0 UAF ===
    let vol_desc = VolumeDescriptor {
        volume_key: "C".to_string(),
        drive_letter: Some('C'),
        mount_root: r"C:\".to_string(),
        ..Default::default()
    };
    let vol = Arc::new(VolumeIndex::new_local(vol_desc));
    vol.with_store_write(|s| {
        for i in 1..=20u64 {
            s.upsert(
                &FileRecordInit {
                    frn: 100 + i,
                    parent_frn: 5,
                    file_name: format!("item_{i:02}.txt"),
                    is_directory: false,
                    file_size: i * 100,
                    ..Default::default()
                },
                true,
                false,
            );
        }
    });

    let vp_store = Arc::new(ViewportSessionStore::new());
    let refs_a: Vec<CompactSlotRef64> = (0..10u32)
        .map(|slot| CompactSlotRef64 {
            slot_idx: slot,
            volume_idx: 0,
            flags: 0,
        })
        .collect();
    let refs_b: Vec<CompactSlotRef64> = (10..20u32)
        .map(|slot| CompactSlotRef64 {
            slot_idx: slot,
            volume_idx: 0,
            flags: 0,
        })
        .collect();

    let vol_gen = vol.index_generation();
    let (sess_a, _) = vp_store.store_sorted_session(
        sid_a,
        true,
        false,
        vol_gen,
        ViewportSortField::Name,
        true,
        vec![Arc::clone(&vol)],
        refs_a,
        0,
    );
    let (sess_b, _) = vp_store.store_sorted_session(
        sid_b,
        true,
        false,
        vol_gen,
        ViewportSortField::Name,
        true,
        vec![Arc::clone(&vol)],
        refs_b,
        0,
    );
    assert_ne!(sess_a, sess_b);

    // 用户 B 开新视口绝不能踢掉用户 A 的视口，且跨 SID 访问/关闭必被拒绝
    let slice_a = vp_store.fetch_page(sess_a, 0, 5, sid_a, None);
    assert!(slice_a.found && !slice_a.stale && slice_a.items.len() == 5);
    let cross_read = vp_store.fetch_page(sess_a, 0, 5, sid_b, None);
    assert!(!cross_read.found && cross_read.stale);
    vp_store.close_session(sess_a, sid_b); // B 无法关闭 A 的会话
    assert!(vp_store.fetch_page(sess_a, 0, 5, sid_a, None).found);

    // 多线程并发 fetchPage + 关闭/重建，靠 Arc<ViewportSession> 保证 0 UAF / 0 panic
    let mut handles = Vec::new();
    for t in 0..4 {
        let store_c = Arc::clone(&vp_store);
        let vol_c = Arc::clone(&vol);
        handles.push(thread::spawn(move || {
            for iter in 0..30 {
                let _ = store_c.fetch_page(sess_b, 0, 4, sid_b, None);
                if t == 0 && iter % 5 == 0 {
                    let _ = store_c.store_sorted_session(
                        sid_a,
                        true,
                        false,
                        vol_c.index_generation(),
                        ViewportSortField::Name,
                        true,
                        vec![Arc::clone(&vol_c)],
                        vec![CompactSlotRef64 {
                            slot_idx: 1,
                            volume_idx: 0,
                            flags: 0,
                        }],
                        0,
                    );
                }
            }
        }));
    }
    for h in handles {
        h.join().expect("concurrent viewport thread");
    }

    // === 隐患 2 根治：QueryEpochRegistry 按 client_sid 隔离取消世代 ===
    let epoch_reg = QueryEpochRegistry::new();
    let tr_a = epoch_reg.tracker_for(sid_a);
    let tr_b = epoch_reg.tracker_for(sid_b);
    let ep_a = tr_a.issue_server_epoch(true);
    let ep_b = tr_b.issue_server_epoch(true);
    epoch_reg.cancel_for_client(sid_a);
    assert!(tr_a.is_server_epoch_stale(ep_a));
    assert!(
        !tr_b.is_server_epoch_stale(ep_b),
        "cancelling user A must never kill user B query"
    );

    // === 隐患 3 根治：HistoryRegistry 按 client_sid 物理分桶 + RFC4180 CSV ===
    let tmp = TempDirGuard::new("hist_iso");
    let hist_reg = HistoryRegistry::with_override_root(tmp.path().to_path_buf());
    hist_reg.bucket_for(sid_a).record_search("alice_query, \"quoted\"", None);
    hist_reg.bucket_for(sid_b).record_search("bob_secret_query", None);
    hist_reg.bucket_for(sid_a).record_run(r"C:\Users\Alice\a.exe", None);

    let items_a = hist_reg.bucket_for(sid_a).get_recent_searches(10, None);
    let items_b = hist_reg.bucket_for(sid_b).get_recent_searches(10, None);
    assert_eq!(items_a.len(), 1);
    assert_eq!(items_a[0].search, "alice_query, \"quoted\"");
    assert_eq!(items_b.len(), 1);
    assert_eq!(items_b[0].search, "bob_secret_query");

    // 清空用户 A 历史绝不影响用户 B
    hist_reg.bucket_for(sid_a).clear_searches(None);
    assert!(hist_reg.bucket_for(sid_a).get_recent_searches(10, None).is_empty());
    assert_eq!(hist_reg.bucket_for(sid_b).get_recent_searches(10, None).len(), 1);

    // RFC4180 CSV 往返（带引号与逗号）
    let csv_s = format_search_history_csv(&items_a);
    let parsed_s = parse_search_history_csv(&csv_s);
    assert_eq!(parsed_s.len(), 1);
    assert_eq!(parsed_s[0].search, "alice_query, \"quoted\"");

    let run_csv = format_run_history_csv([&t3k_service::query::history::RunRecord {
        filename: r#"C:\Docs\a, "b".txt"#.to_string(),
        run_count: 7,
        last_run_date: 133_900_000_000_000_000,
    }]);
    let parsed_r = parse_run_history_csv(&run_csv);
    assert_eq!(parsed_r.len(), 1);
    assert_eq!(parsed_r[0].filename, r#"C:\Docs\a, "b".txt"#);
    assert_eq!(parsed_r[0].run_count, 7);
}

#[test]
fn duplicate_engine_blocks_non_admin_cross_account_side_channel() {
    // 用户 A 拥有 1 份 secret.pdf，用户 B 拥有 1 份同名同大小 secret.pdf；
    // 非管理员 Alice 执行 dupe:/sizedupe: 经 ACL 过滤后二次判重必须返回 0 条，防止探测 Bob 是否存在同名文件！
    let alice = PipeClientAuthSession::synthetic_for_test(
        "S-1-5-21-1-2-3-1001",
        false,
        r"C:\Users\",
        r"C:\Users\Alice\",
    );
    let mut items = vec![
        make_item(r"C:\Users\Alice\secret.pdf", false, 8192, 0, 0),
        make_item(r"C:\Users\Bob\secret.pdf", false, 8192, 0, 0),
    ];
    let groups = filter_duplicates_with_acl_guard(
        &mut items,
        SearchDuplicateMode::FileName,
        alice.is_admin,
        |p| is_path_allowed_for_client(p, &alice),
    );
    assert_eq!(groups, 0);
    assert!(
        items.is_empty(),
        "non-admin must not see single remaining item from cross-account duplicate pair"
    );

    // 若 Alice 自己有 2 份同大小文件，则正常返回 2 条 1 组
    let mut alice_own = vec![
        make_item(r"C:\Users\Alice\a.bin", false, 65536, 0, 0),
        make_item(r"C:\Users\Alice\b.bin", false, 65536, 0, 0),
        make_item(r"C:\Users\Bob\c.bin", false, 65536, 0, 0),
    ];
    let own_groups = filter_duplicates_with_acl_guard(
        &mut alice_own,
        SearchDuplicateMode::FileSize,
        alice.is_admin,
        |p| is_path_allowed_for_client(p, &alice),
    );
    assert_eq!(own_groups, 1);
    assert_eq!(alice_own.len(), 2);
}

#[test]
fn content_simd_cache_breaker_zero_com_skip_and_ifilter_frames() {
    // 1. 直调 tools3000_content_rs SIMD 核与 4 档相关性评分
    let sample = "Line 1 intro\nLine 2 RustZeroCopyEngine handles NTFS fast\nLine 3 tail";
    let terms = vec!["RustZeroCopyEngine".to_string(), "NTFS".to_string()];
    let snips = match_text_with_rust_simd_kernel(sample, &terms, false, 3, &|| false);
    assert_eq!(snips.len(), 1);
    assert_eq!(snips[0].line_number, 2);
    let rel = assess_content_relevance(&snips, &terms, false);
    assert!(rel.tier <= 2 && rel.score > 0);

    // 2. flate2 纯 Rust 压缩 LRU 内容缓存往返
    let cache = ContentTextCache::default();
    let payload = "Rust pure flate2 compressed text payload ".repeat(64);
    cache.put(r"C:\Work\a.docx", 1234, 9999, &payload);
    let (cached_txt, truncated) = cache
        .get_with_truncation(r"C:\Work\a.docx", 1234, 9999)
        .expect("cache hit");
    assert_eq!(cached_txt, payload);
    assert!(!truncated);
    assert!(cache.get_with_truncation(r"C:\Work\a.docx", 1234, 10000).is_none());

    // 3. SlowFileCircuitBreaker 毒丸熔断（path+size+mtime+TTL）
    let breaker = SlowFileCircuitBreaker::default();
    breaker.record_slow_file(r"C:\Broken\toxic.doc", 900_000, 12345, 2_500, 1_000);
    assert!(breaker.should_skip(r"C:\Broken\toxic.doc", 900_000, 12345, 5_000));
    // 文件修改时间变化 -> 立即解封重试
    assert!(!breaker.should_skip(r"C:\Broken\toxic.doc", 900_000, 12346, 5_000));
    // TTL 超期 -> 自动失效
    assert!(!breaker.should_skip(
        r"C:\Broken\toxic.doc",
        900_000,
        12345,
        1_000 + 11 * 60 * 1000
    ));

    // 4. 3 层快慢车道与舱壁
    assert_eq!(
        classify_content_candidate_lane("a.txt", 1024, false),
        ContentCandidateLane::FastText
    );
    assert_eq!(
        classify_content_candidate_lane("a.docx", 1024, true),
        ContentCandidateLane::StructuredDoc
    );
    assert_eq!(
        classify_content_candidate_lane("a.doc", 1024, true),
        ContentCandidateLane::HeavyComOrPdf
    );
    let bulkhead = HeavyFormatBulkhead::new(1);
    let p1 = bulkhead.try_acquire();
    assert!(p1.is_some());
    assert!(bulkhead.try_acquire().is_none());
    drop(p1);
    assert!(bulkhead.try_acquire().is_some());

    // 5. 零 COM 安全跳过：加密 OLE2 伪装 .docx、非 %PDF- / 加密 /Encrypt PDF、云占位符
    let mut fake_encrypted_docx = Vec::from(OLE2_MAGIC);
    fake_encrypted_docx.extend_from_slice(b"EncryptedPackage");
    assert!(should_skip_encrypted_ooxml_without_com("docx", &fake_encrypted_docx));
    assert!(extract_zip_xml_text_from_bytes("docx", &fake_encrypted_docx).is_none());

    assert!(should_skip_pdf_without_com(b"NOT_A_PDF_HEADER"));
    assert!(should_skip_pdf_without_com(
        b"%PDF-1.7\n1 0 obj << /Encrypt 2 0 R >> endobj\n"
    ));
    assert!(extract_pdf_text_from_bytes(b"%PDF-1.7\n<< /Encrypt 9 0 R >>").is_none());

    // 合法 PDF（带 FlateDecode 压缩流）纯内存提取成功
    let mut zenc = ZlibEncoder::new(Vec::new(), Compression::default());
    zenc.write_all(b"BT (HelloPureRustPDF) Tj ET").expect("zlib write");
    let compressed = zenc.finish().expect("zlib finish");
    let mut valid_pdf = b"%PDF-1.7\n1 0 obj\n<< /Filter /FlateDecode >>\nstream\n".to_vec();
    valid_pdf.extend_from_slice(&compressed);
    valid_pdf.extend_from_slice(b"\nendstream\nendobj\n%%EOF");
    let pdf_text = extract_pdf_text_from_bytes(&valid_pdf).expect("extract pure rust pdf");
    assert!(pdf_text.contains("HelloPureRustPDF"));

    // 最小标准合法 ZIP/DOCX（Local Header + Deflate word/document.xml + Central Directory + EOCD）
    let xml = b"<w:document><w:p><w:t>HelloOOXML &amp; Rust</w:t></w:p></w:document>";
    let mut denc = DeflateEncoder::new(Vec::new(), Compression::default());
    denc.write_all(xml).expect("deflate write");
    let comp_xml = denc.finish().expect("deflate finish");
    let name = b"word/document.xml";
    let mut zip = Vec::new();
    // 1. Local file header (30 + name.len() + comp_xml.len())
    zip.extend_from_slice(&0x0403_4B50u32.to_le_bytes());
    zip.extend_from_slice(&20u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&8u16.to_le_bytes()); // Deflate
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u32.to_le_bytes());
    zip.extend_from_slice(&(comp_xml.len() as u32).to_le_bytes());
    zip.extend_from_slice(&(xml.len() as u32).to_le_bytes());
    zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(name);
    zip.extend_from_slice(&comp_xml);
    // 2. Central directory file header (46 + name.len())
    let cd_offset = zip.len() as u32;
    zip.extend_from_slice(&0x0201_4B50u32.to_le_bytes());
    zip.extend_from_slice(&20u16.to_le_bytes());
    zip.extend_from_slice(&20u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&8u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u32.to_le_bytes());
    zip.extend_from_slice(&(comp_xml.len() as u32).to_le_bytes());
    zip.extend_from_slice(&(xml.len() as u32).to_le_bytes());
    zip.extend_from_slice(&(name.len() as u16).to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u32.to_le_bytes());
    zip.extend_from_slice(&0u32.to_le_bytes()); // local header offset = 0
    zip.extend_from_slice(name);
    let cd_size = (zip.len() as u32) - cd_offset;
    // 3. End of central directory (22B)
    zip.extend_from_slice(&0x0605_4B50u32.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    zip.extend_from_slice(&1u16.to_le_bytes());
    zip.extend_from_slice(&1u16.to_le_bytes());
    zip.extend_from_slice(&cd_size.to_le_bytes());
    zip.extend_from_slice(&cd_offset.to_le_bytes());
    zip.extend_from_slice(&0u16.to_le_bytes());
    let docx_text = extract_zip_xml_text_from_bytes("docx", &zip).expect("extract zip xml");
    assert!(docx_text.contains("HelloOOXML & Rust"));

    // .eml 0 COM 纯文本编码提取 + DXF 组码提取
    let eml_text = decode_plain_text_bytes(b"From: a@example.com\r\nSubject: Invoice 2026\r\n\r\nBody")
        .expect("decode eml");
    assert!(eml_text.contains("Invoice 2026"));
    let dxf_text = extract_dxf_text_from_bytes(b"0\nTEXT\n1\nSteelBeam_42\n0\nEOF\n")
        .expect("extract dxf");
    assert!(dxf_text.contains("SteelBeam_42"));

    // 云占位符 0 水合保护
    assert!(is_cloud_placeholder_attrs(
        FILE_ATTRIBUTE_RECALL_ON_DATA_ACCESS.0
    ));
    assert!(is_cloud_placeholder_attrs(FILE_ATTRIBUTE_OFFLINE.0));
    assert!(!is_cloud_placeholder_attrs(0x20));

    // #540 进程外 IFilter：主进程绝非 worker；40B T3IF / 16B T3OK 严格二进制对齐与编解码
    assert!(!is_inside_ifilter_worker_process());
    assert_eq!(std::mem::size_of::<IFilterWorkerRequestHeader>(), 40);
    assert_eq!(std::mem::size_of::<IFilterWorkerResponseHeader>(), 16);

    let req_frame = encode_worker_request_frame(
        0x1234,
        65536,
        DEFAULT_IFILTER_WORKER_TIMEOUT_MS,
        true,
        r"C:\Temp\sample.doc",
        "doc",
    );
    let req_hdr_bytes: [u8; 40] = req_frame[..40].try_into().expect("40B req hdr");
    let decoded_req = IFilterWorkerRequestHeader::from_le_bytes(&req_hdr_bytes);
    assert_eq!(decoded_req.magic, IFILTER_PROTOCOL_MAGIC_REQ);
    assert_eq!(decoded_req.inherited_file_handle_value, 0x1234);
    assert_eq!(decoded_req.ext_utf8_bytes, 3);

    let resp_frame = encode_worker_response_frame(IFILTER_STATUS_OK, "Extracted DOC text");
    let resp_hdr_bytes: [u8; 16] = resp_frame[..16].try_into().expect("16B resp hdr");
    let hdr_resp = IFilterWorkerResponseHeader::from_le_bytes(&resp_hdr_bytes);
    assert_eq!(hdr_resp.magic, IFILTER_PROTOCOL_MAGIC_RESP);
    let (st, txt) = parse_worker_response_frame(&resp_frame).expect("parse full T3OK");
    assert_eq!(st, IFILTER_STATUS_OK);
    assert_eq!(txt, "Extracted DOC text");
    assert!(parse_worker_response_frame(&resp_frame[..10]).is_none());

    // 真实小文件磁盘内容检索（纯文本快车道，验证 ContentSearchEngine::search_file）
    let tmp = TempDirGuard::new("content_disk");
    let txt_path = tmp.path().join("notes.eml");
    fs::write(&txt_path, "Subject: Quarterly\nFinding RustServiceToken99 here\n")
        .expect("write eml");
    let engine = ContentSearchEngine::new();
    let hits = engine.search_file(
        &txt_path.to_string_lossy(),
        &["RustServiceToken99".to_string()],
        false,
        3,
        &|| false,
        Some(&ContentFormatFilter::from_lists(&[], &[])),
    );
    assert_eq!(hits.len(), 1);
    assert_eq!(hits[0].line_number, 2);
    let _check_snip_fields: &ContentSnippet = &hits[0];
    assert!(_check_snip_fields.line_content.contains("RustServiceToken99"));
}
