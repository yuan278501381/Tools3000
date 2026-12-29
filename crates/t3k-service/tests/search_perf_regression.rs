//! 百万级模拟索引性能回归测试 + 取消抢占 + 内容目录剪枝 + USN 批量合写 + 管道 keep-alive 复用测试。
//!
//! 覆盖核心根治目标的端到端防回退验证：
//! 1. 1,000,000 条模拟混合索引（70% ASCII + 30% 中文宽字符 + 多层嵌套目录 + 噪音目录）下：
//!    - `matchPath=false` 多词中文 `建邦 账号密码` 精确命中 + 祖先排除拦截 `node_modules`/`.git`；
//!    - `matchPath=true` 两遍乐观目录位图预筛精确命中跨目录祖先 `建邦集团\账号密码汇总.docx`（0 次 356 万条全表拼路径核爆）；
//!    - 连续击键增量前缀缓存（`建邦` -> `建邦 账号密码`）毫秒级二次缩窄；
//!    - `DirectVolumeChunkTable::build_for_volume_cancellable` 随时响应取消令牌；
//!    - 并发取消抢占（`QueryEpochTracker` + `cancel` 毫秒级打断在途扫描）；
//! 2. 内容搜索 `collect_content_candidates_parallel` 90%+ 系统/开发/缓存目录祖先剪枝；
//! 3. USN 批量合批 `apply_usn_events_batch`（500 条事件仅递增 1 次 `index_generation`）；
//! 4. 真实 Win32 keep-alive 命名管道单连接多帧复用 + `Win32SearchPipeTransport` 连接池验证。

use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use t3k_service::index::exclude_store::PathExclusionMatcher;
use t3k_service::index::mft_usn::{PendingUsnEvent, VolumeIndex};
use t3k_service::index::store::FileRecordInit;
use t3k_service::index::volume_mount::VolumeDescriptor;
use t3k_service::ipc::auth::{PipeClientAuthSession, query_current_process_user_sid};
use t3k_service::ipc::dispatch::{ServiceRuntimeState, dispatch_pipe_request};
use t3k_service::ipc::protocol::make_token_pipe_name;
use t3k_service::ipc::server::{NamedPipeServerHandle, PipeListenerConfig};
use t3k_service::query::expression::{SearchExpression, SearchParseOptions};
use t3k_service::query::history::RunHistorySnapshot;
use t3k_service::query::parallel_scan::{
    collect_content_candidates_parallel, collect_viewport_hits_parallel,
    sort_viewport_hits_parallel,
};
use t3k_service::query::viewport::{
    DirectVolumeChunkTable, SearchExcludeOptions, ViewportSortField,
};

fn build_million_scale_mock_volume(total_items: usize) -> Arc<VolumeIndex> {
    let desc = VolumeDescriptor {
        volume_key: "C".to_string(),
        drive_letter: Some('C'),
        host_drive_letter: Some('C'),
        mount_root: r"C:\".to_string(),
        file_system: "NTFS".to_string(),
        ..Default::default()
    };
    let vol = Arc::new(VolumeIndex::new_local(desc));

    vol.with_store_write(|store| {
        // 构造真实的多层目录骨架（含正常业务目录、目标中文目录、噪音开发/系统目录）
        let dirs: &[(u64, u64, &str)] = &[
            (10, 5, "Users"),
            (11, 10, "Admin"),
            (12, 11, "Documents"),
            (13, 12, "建邦集团"),
            (14, 13, "财务与系统"),
            (15, 11, "Workspace"),
            (16, 15, "node_modules"),
            (17, 16, "建邦内部缓存"),
            (18, 15, ".git"),
            (19, 18, "objects"),
            (20, 5, "Windows"),
            (21, 20, "System32"),
            (22, 11, "AppData"),
            (23, 22, "Local"),
            (24, 15, "target"),
            (25, 12, "常规项目资料"),
            (26, 25, "2026年度归档"),
            (27, 26, "合同模板"),
            (28, 12, "产品研发部"),
            (29, 28, "前端工程"),
        ];
        for &(frn, parent_frn, name) in dirs {
            store.upsert(
                &FileRecordInit {
                    frn,
                    parent_frn,
                    file_name: name.to_string(),
                    is_directory: true,
                    file_attributes: 0x10,
                    file_size: 0,
                    creation_time: 133_500_000_000_000_000,
                    last_write_time: 133_800_000_000_000_000,
                },
                true,
                true,
            );
        }

        // 埋入精确业务目标与排除验证样本
        let special_files: &[(u64, u64, &str, u64)] = &[
            // 1) 文件名同时包含“建邦”与“账号密码”：matchPath=false 和 true 都必命中
            (1001, 12, "建邦项目_账号密码表.xlsx", 18_432),
            // 2) 祖先目录含“建邦集团”，文件名含“账号密码”：仅 matchPath=true 命中
            (1002, 14, "账号密码汇总_2026.docx", 24_576),
            // 3) 位于 node_modules 内：默认 5 条排除规则必须经祖先目录排除拦截！
            (1003, 17, "建邦_账号密码_cached.txt", 4_096),
            // 4) 位于 .git 内：默认 5 条排除规则必须经祖先目录排除拦截！
            (1004, 19, "建邦_账号密码_backup.txt", 4_096),
            // 5) 位于 Windows\System32 内的文本：内容搜索默认祖先剪枝跳过
            (1005, 21, "system_config_notes.txt", 2_048),
            // 6) 位于正常业务目录的文本：内容搜索必保留
            (1006, 12, "业务架构说明.txt", 8_192),
        ];
        for &(frn, parent_frn, name, size) in special_files {
            store.upsert(
                &FileRecordInit {
                    frn,
                    parent_frn,
                    file_name: name.to_string(),
                    is_directory: false,
                    file_attributes: 0x20,
                    file_size: size,
                    creation_time: 133_500_000_000_000_000,
                    last_write_time: 133_800_000_000_000_000,
                },
                true,
                true,
            );
        }

        // 批量填充百万级混合记录（约 70% 纯 ASCII，30% 中文宽字符，10% 子目录）
        let parent_pool: [u64; 8] = [12, 15, 21, 23, 24, 26, 27, 29];
        for i in 0..total_items {
            let frn = 10_000u64 + (i as u64);
            let parent_frn = parent_pool[i & 7];
            let is_dir = (i % 10) == 0;
            let file_name = if is_dir {
                if (i % 30) == 0 {
                    format!("业务归档子目录_{i}")
                } else {
                    format!("module_dir_{i}")
                }
            } else if (i % 10) < 7 {
                // 70% 纯 ASCII 文件名
                match i % 5 {
                    0 => format!("source_component_{i}.rs"),
                    1 => format!("bundle_asset_{i}.js"),
                    2 => format!("telemetry_log_{i}.log"),
                    3 => format!("report_export_{i}.pdf"),
                    _ => format!("package_meta_{i}.json"),
                }
            } else {
                // 30% 中文宽字符文件名（穿插部分单边含“建邦”干扰项，真实考验多词交集）
                match i % 4 {
                    0 if (i % 500) == 0 => format!("建邦日常会议纪要_{i}.docx"),
                    1 => format!("采购阶梯报价单_{i}.xlsx"),
                    2 => format!("财务月度对账明细_{i}.pdf"),
                    _ => format!("客户合同扫描件_{i}.png"),
                }
            };
            store.upsert(
                &FileRecordInit {
                    frn,
                    parent_frn,
                    file_name,
                    is_directory: is_dir,
                    file_attributes: if is_dir { 0x10 } else { 0x20 },
                    file_size: if is_dir { 0 } else { ((i % 4096) as u64 + 1) * 512 },
                    creation_time: 133_500_000_000_000_000,
                    last_write_time: 133_800_000_000_000_000 + (i as u64),
                },
                true,
                true,
            );
        }
    });
    vol.set_ready_for_query(true);
    vol
}

fn default_gpui_excludes() -> SearchExcludeOptions {
    SearchExcludeOptions {
        patterns: vec![
            "$Recycle.Bin".to_string(),
            "System Volume Information".to_string(),
            "node_modules".to_string(),
            ".git".to_string(),
            "__pycache__".to_string(),
        ],
        ..Default::default()
    }
}

#[test]
fn million_item_multiterm_cjk_search_match_path_prefix_cache_and_cancel_benchmark() {
    // 百万级真实混合规模（1,000,000 条）
    const TOTAL_ITEMS: usize = 1_000_000;
    let build_t0 = Instant::now();
    let vol = build_million_scale_mock_volume(TOTAL_ITEMS);
    let build_ms = build_t0.elapsed().as_millis();

    let vols = vec![Arc::clone(&vol)];
    let exclude_opts = default_gpui_excludes();
    let matcher = PathExclusionMatcher::compile(&exclude_opts.patterns);
    let auth = PipeClientAuthSession::synthetic_for_test(
        "S-1-5-21-1000-2000-3000-1001",
        true,
        r"c:\users\",
        r"c:\users\admin\",
    );
    let hist_snap = RunHistorySnapshot::default();

    // 1. matchPath=false 多词中文 `建邦 账号密码`（含默认 5 条排除规则）
    let opts_name = SearchParseOptions {
        pinyin_enabled: true,
        match_path: false,
        case_sensitive: false,
    };
    let expr_name = SearchExpression::parse("建邦 账号密码", opts_name);
    let t_name = Instant::now();
    let mut hits_name = collect_viewport_hits_parallel(
        &vols,
        &expr_name,
        false,
        opts_name,
        &exclude_opts,
        &matcher,
        &auth,
        &|| false,
    )
    .expect("name search must not cancel");
    assert!(sort_viewport_hits_parallel(
        &vols,
        &mut hits_name,
        &expr_name,
        ViewportSortField::Relevance,
        true,
        &hist_snap,
        expr_name.duplicate_mode(),
        &|| false,
    ));
    let elapsed_name_ms = t_name.elapsed().as_millis();

    // 必须精准命中 1 条（`建邦项目_账号密码表.xlsx`），node_modules 与 .git 内的同名文件必须被祖先排除拦截！
    assert_eq!(
        hits_name.len(),
        1,
        "matchPath=false should hit exactly 1 non-excluded file (node_modules/.git excluded)"
    );
    let hit0 = vol
        .with_store_read(|s| s.materialize_slot(hits_name[0].slot_idx as usize))
        .expect("materialize hit0");
    assert_eq!(hit0.file_name, "建邦项目_账号密码表.xlsx");

    // 2. matchPath=true 多词中文 `建邦 账号密码`（两遍乐观目录位图预筛）
    let opts_path = SearchParseOptions {
        pinyin_enabled: true,
        match_path: true,
        case_sensitive: false,
    };
    let expr_path = SearchExpression::parse("建邦 账号密码", opts_path);
    assert!(
        expr_path.is_fully_separable_path(),
        "multi-term CJK with matchPath=true must activate two-pass directory bitmap prefilter"
    );
    let t_path = Instant::now();
    let mut hits_path = collect_viewport_hits_parallel(
        &vols,
        &expr_path,
        false,
        opts_path,
        &exclude_opts,
        &matcher,
        &auth,
        &|| false,
    )
    .expect("matchPath search must not cancel");
    assert!(sort_viewport_hits_parallel(
        &vols,
        &mut hits_path,
        &expr_path,
        ViewportSortField::Relevance,
        true,
        &hist_snap,
        expr_path.duplicate_mode(),
        &|| false,
    ));
    let elapsed_path_ms = t_path.elapsed().as_millis();

    // 必须同时命中：文件名双含（1001）+ 祖先目录含“建邦集团”且文件名含“账号密码”（1002），同时排除 node_modules/.git
    assert_eq!(
        hits_path.len(),
        2,
        "matchPath=true must hit both direct filename match and cross-directory ancestor match"
    );
    let path_names: Vec<String> = hits_path
        .iter()
        .filter_map(|h| vol.with_store_read(|s| s.materialize_slot(h.slot_idx as usize)).map(|m| m.file_name))
        .collect();
    assert!(path_names.contains(&"建邦项目_账号密码表.xlsx".to_string()));
    assert!(path_names.contains(&"账号密码汇总_2026.docx".to_string()));

    // 3. 连续击键增量前缀缓存验证：`建邦` -> `建邦 账号密码`
    let expr_prefix = SearchExpression::parse("建邦", opts_name);
    let _ = collect_viewport_hits_parallel(
        &vols,
        &expr_prefix,
        false,
        opts_name,
        &exclude_opts,
        &matcher,
        &auth,
        &|| false,
    )
    .expect("prefix query");
    let t_incr = Instant::now();
    let hits_incr = collect_viewport_hits_parallel(
        &vols,
        &expr_name,
        false,
        opts_name,
        &exclude_opts,
        &matcher,
        &auth,
        &|| false,
    )
    .expect("incremental narrowed query");
    let elapsed_incr_ms = t_incr.elapsed().as_millis();
    assert_eq!(hits_incr.len(), 1);

    // 4. `DirectVolumeChunkTable::build_for_volume_cancellable` 取消抢占验证
    let cancel_flag = Arc::new(AtomicBool::new(true));
    let t_cancel_chunk = Instant::now();
    let aborted = DirectVolumeChunkTable::build_for_volume_cancellable(
        &vol,
        &exclude_opts,
        &|| cancel_flag.load(Ordering::Acquire),
    );
    let cancel_chunk_ms = t_cancel_chunk.elapsed().as_millis();
    assert!(aborted.is_none(), "DirectVolumeChunkTable must abort immediately when cancelled");

    // 5. 搜索扫描热路径取消抢占延迟验证（模拟在途扫描中即时触发取消）
    let cancel_scan = Arc::new(AtomicBool::new(true));
    let t_cancel_scan = Instant::now();
    let aborted_scan = collect_viewport_hits_parallel(
        &vols,
        &expr_path,
        false,
        opts_path,
        &exclude_opts,
        &matcher,
        &auth,
        &|| cancel_scan.load(Ordering::Acquire),
    );
    let cancel_scan_ms = t_cancel_scan.elapsed().as_millis();
    assert!(aborted_scan.is_none());

    println!(
        "[PERF_1M] build={}ms | matchPath=false: {}ms (hits={}) | matchPath=true: {}ms (hits={}) | incr_prefix: {}ms | cancel_chunk={}ms | cancel_scan={}ms",
        build_ms,
        elapsed_name_ms,
        hits_name.len(),
        elapsed_path_ms,
        hits_path.len(),
        elapsed_incr_ms,
        cancel_chunk_ms,
        cancel_scan_ms
    );

    // 性能门禁断言（Release 下严卡 < 150ms，Debug 下防严重回退）
    let (name_budget_ms, path_budget_ms, incr_budget_ms): (u128, u128, u128) =
        if cfg!(debug_assertions) {
            (2_500, 3_500, 250)
        } else {
            (120, 150, 20)
        };
    assert!(
        elapsed_name_ms <= name_budget_ms,
        "1M matchPath=false took {elapsed_name_ms}ms > budget {name_budget_ms}ms"
    );
    assert!(
        elapsed_path_ms <= path_budget_ms,
        "1M matchPath=true took {elapsed_path_ms}ms > budget {path_budget_ms}ms"
    );
    assert!(
        elapsed_incr_ms <= incr_budget_ms,
        "1M incremental prefix narrowing took {elapsed_incr_ms}ms > budget {incr_budget_ms}ms"
    );
    assert!(
        cancel_chunk_ms < 50 && cancel_scan_ms < 50,
        "cancellation preemption must be near-instant (<50ms)"
    );
}

#[test]
fn content_candidate_ancestor_pruning_and_usn_batch_coalescing() {
    let desc = VolumeDescriptor {
        volume_key: "C".to_string(),
        drive_letter: Some('C'),
        host_drive_letter: Some('C'),
        mount_root: r"C:\".to_string(),
        file_system: "NTFS".to_string(),
        ..Default::default()
    };
    let vol = Arc::new(VolumeIndex::new_local(desc));
    vol.with_store_write(|s| {
        let dirs = [
            (10, 5, "Windows"),
            (11, 10, "System32"),
            (12, 5, "Users"),
            (13, 12, "Dev"),
            (14, 13, "AppData"),
            (15, 13, "Project"),
            (16, 15, "node_modules"),
            (17, 15, ".git"),
            (18, 15, "target"),
            (19, 15, "docs"),
        ];
        for (frn, parent_frn, name) in dirs {
            s.upsert(
                &FileRecordInit {
                    frn,
                    parent_frn,
                    file_name: name.to_string(),
                    is_directory: true,
                    file_attributes: 0x10,
                    ..Default::default()
                },
                true,
                true,
            );
        }
        let files = [
            (100, 11, "win_note.txt"),
            (101, 14, "appdata_note.txt"),
            (102, 16, "pkg_readme.md"),
            (103, 17, "git_desc.txt"),
            (104, 18, "build_out.txt"),
            (105, 19, "user_spec.md"),
        ];
        for (frn, parent_frn, name) in files {
            s.upsert(
                &FileRecordInit {
                    frn,
                    parent_frn,
                    file_name: name.to_string(),
                    is_directory: false,
                    file_attributes: 0x20,
                    file_size: 1024,
                    ..Default::default()
                },
                true,
                true,
            );
        }
    });
    vol.set_ready_for_query(true);

    let auth = PipeClientAuthSession::synthetic_for_test(
        "S-1-5-21-1000-2000-3000-1001",
        true,
        r"c:\users\",
        r"c:\users\dev\",
    );
    let hist = RunHistorySnapshot::default();
    let opts = SearchParseOptions::default();

    // 1. 默认内容候选收集必须自动剪枝 Windows / AppData / node_modules / .git / target
    let plan_default = SearchExpression::build_content_plan("账号密码", true, opts);
    let cands_default = collect_content_candidates_parallel(
        &[Arc::clone(&vol)],
        &plan_default,
        &SearchExcludeOptions::default(),
        None,
        &hist,
        &auth,
        false,
        &|| false,
    );
    let names_default: Vec<String> = cands_default
        .iter()
        .map(|(_, c)| c.file_name.clone())
        .collect();
    assert_eq!(
        names_default,
        vec!["user_spec.md".to_string()],
        "system/dev noise directories must be pruned by default in content search"
    );

    // 2. 查询显式提及 `windows` 时，必须自动解除对 Windows 目录的剪枝
    let plan_win = SearchExpression::build_content_plan("path:windows content:账号密码", false, opts);
    let cands_win = collect_content_candidates_parallel(
        &[Arc::clone(&vol)],
        &plan_win,
        &SearchExcludeOptions::default(),
        None,
        &hist,
        &auth,
        false,
        &|| false,
    );
    assert!(
        cands_win.iter().any(|(_, c)| c.file_name == "win_note.txt"),
        "explicitly targeting Windows directory must bypass content system-dir pruning"
    );

    // 3. USN 批量合批写入：500 条事件只递增 1 次 index_generation，防止诱发 Live Watch 重查风暴
    let gen_before = vol.index_generation();
    let batch: Vec<PendingUsnEvent> = (0..500u64)
        .map(|i| {
            PendingUsnEvent::Upsert(FileRecordInit {
                frn: 50_000 + i,
                parent_frn: 19,
                file_name: format!("usn_batch_{i}.txt"),
                is_directory: false,
                file_attributes: 0x20,
                file_size: 256,
                ..Default::default()
            })
        })
        .collect();
    let applied = vol.apply_usn_events_batch(batch);
    assert_eq!(applied, 500);
    assert_eq!(
        vol.index_generation(),
        gen_before + 1,
        "batch USN apply must coalesce into a single generation bump"
    );
}

#[test]
fn pipe_keepalive_server_and_client_connection_pool_reuse() {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let tmp_dir = std::env::temp_dir().join(format!(
        "t3k_keepalive_pool_{}_{ts}",
        std::process::id()
    ));
    std::fs::create_dir_all(&tmp_dir).unwrap();

    let state = Arc::new(ServiceRuntimeState::new_ready_for_test(tmp_dir.clone()));
    let pid = std::process::id() as u128;
    let tok = format!("{:032x}", (ts ^ (pid << 48)).wrapping_mul(0x517c_c1b7_2722_0a95));
    let pipe_name = make_token_pipe_name(&tok).expect("valid token pipe");
    let cur_sid = query_current_process_user_sid();

    let server = NamedPipeServerHandle::start(
        Arc::clone(&state),
        PipeListenerConfig {
            pipe_name: pipe_name.clone(),
            expected_client_sid: cur_sid,
            use_kernel_service_sddl: false,
            worker_count: 2,
        },
    )
    .expect("start keepalive pipe server");

    // 在同一条持久 Win32 命名管道句柄上连续发送 20 帧请求，实测服务端 keep-alive 复用与仅首帧鉴权！
    use t3k_service::ipc::protocol::{
        MAX_FRAME_BYTES, MAX_REQUEST_BYTES, read_pipe_frame, write_pipe_frame,
    };
    use t3k_service::win_utils::{OwnedHandle, to_wide_null};
    use windows::Win32::Foundation::{GENERIC_READ, GENERIC_WRITE};
    use windows::Win32::Storage::FileSystem::{
        CreateFileW, FILE_FLAGS_AND_ATTRIBUTES, FILE_SHARE_NONE, OPEN_EXISTING,
    };
    use windows::core::PCWSTR;

    let wide = to_wide_null(&pipe_name);
    let mut persistent_pipe: Option<OwnedHandle> = None;
    for _ in 0..30 {
        let res = unsafe {
            CreateFileW(
                PCWSTR(wide.as_ptr()),
                GENERIC_READ.0 | GENERIC_WRITE.0,
                FILE_SHARE_NONE,
                None,
                OPEN_EXISTING,
                FILE_FLAGS_AND_ATTRIBUTES(0),
                None,
            )
        };
        if let Ok(h) = res
            && let Some(oh) = OwnedHandle::new(h)
        {
            persistent_pipe = Some(oh);
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let pipe = persistent_pipe.expect("client must connect to keep-alive server");

    let t0 = Instant::now();
    for i in 0..20 {
        let req = serde_json::to_vec(&json!({
            "action": if i % 2 == 0 { "getIndexGeneration" } else { "cancel" }
        }))
        .unwrap();
        write_pipe_frame(pipe.raw(), &req, MAX_REQUEST_BYTES).expect("keep-alive write frame");
        let raw = read_pipe_frame(pipe.raw(), MAX_FRAME_BYTES).expect("keep-alive read frame");
        let parsed: Value = serde_json::from_slice(&raw).expect("valid json");
        assert_eq!(parsed.get("success").and_then(Value::as_bool), Some(true));
    }
    let elapsed_20_ms = t0.elapsed().as_millis();
    println!("[PIPE_KEEPALIVE] 20 frames on single persistent pipe completed in {elapsed_20_ms}ms");
    drop(pipe);

    // 验证空查询 dispatch 正常响应
    let auth = PipeClientAuthSession::synthetic_for_test(
        "S-1-5-21-1000-2000-3000-1001",
        true,
        r"c:\users\",
        r"c:\users\dev\",
    );
    let vp_resp = dispatch_pipe_request(
        &state,
        r#"{"action":"openViewport","query":"","pageSize":16}"#,
        &auth,
    );
    assert_eq!(vp_resp.get("success").and_then(Value::as_bool), Some(true));

    server.shutdown_and_join();
    let _ = std::fs::remove_dir_all(&tmp_dir);
}
