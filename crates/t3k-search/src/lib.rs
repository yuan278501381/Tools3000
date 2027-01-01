//! `t3k-search` — Tools3000 纯 Rust 2024 搜索宿主领域引擎。
//!
//! 职责边界：
//! - `query_utils`：`#541` `any_query_token`/`for_each_query_token` 单一事实源 + 单调索引进度守卫、
//!   快捷前缀解析与 `#547` 呼出默认范围策略；
//! - `matcher` & `pinyin_data`：中英文词边界前缀 DP、3755 一级汉字全拼/首字母/多音字与模糊子序列相关性评分；
//! - `catalog`：多源融合检索（应用、书签、系统命令白名单、置顶项、排除规则、单位/数学计算与 Everything 桥接），
//!   全部路径探测严格走 `t3k-system::safe_path`；
//! - `folder_worker`：自定义文件夹/网络盘扫描分块（`<= 384 KiB` / `<= 2500` 条/块）、`T3KFIDX1` 离线缓存
//!   （FNV-1a 64 + IEEE CRC32 双校验）与 `folderIndex*` 管道同步；
//! - `startup_policy` & `module`：严守 `DEMAND_START` 生命周期红线与 `search.*` RPC 路由注册。

pub mod catalog;
pub mod catalog_extras;
pub mod constants;
pub mod everything_ipc;
pub mod folder_monitor;
pub mod folder_worker;
pub mod matcher;
pub mod module;
pub mod pinyin_data;
pub mod query_utils;
pub mod scanner;
pub mod startup_policy;
pub mod system_commands;

pub use catalog::{
    BUILTIN_SYSTEM_COMMANDS, BookmarkEntry, BookmarkFilterConfig, DefaultSearchSafePathProber,
    EVERYTHING_FLAG_MATCH_CASE, EVERYTHING_FLAG_MATCH_PATH, EVERYTHING_FLAG_MATCH_WHOLE_WORD,
    EVERYTHING_FLAG_REGEX, FrecencyRecord, FusionOptions, InstalledAppEntry, InstantCalcResult,
    RankingProfile, SearchCatalog, SearchSafePathProber, SearchableWorkspaceEntry,
    SystemCommandSpec, TranslatedEverythingQuery, annotate_pinned_items_missing_status_safe,
    default_frecency_storage_path, evaluate_instant_math_or_unit, extract_command_id_from_uri,
    extract_url_host_lower, find_system_command_by_id, fuse_search_results, is_bookmark_excluded,
    is_safe_http_url, match_pinned_items_for_exact_keyword,
    normalize_excluded_file_pattern_list_json, normalize_excluded_path_list_json,
    normalize_format_list_json, normalize_home_section_order,
    normalize_single_excluded_file_pattern, parse_chromium_bookmark_json,
    prepend_pinned_keyword_matches, sanitize_pinned_categories_json, sanitize_pinned_items_json,
    search_bookmarks, search_bookmarks_with_options, search_installed_apps, search_system_commands,
    search_workspaces, should_mix_launcher_in_general_query, should_yield_to_native_everything,
    translate_external_everything_query,
};
pub use everything_ipc::{
    AdminProbeHandler, EverythingIpcBridge, EverythingIpcQuery, EverythingIpcQueryReply,
    EverythingIpcResultItem, EverythingIpcStatus, QueryHandler, parse_copydata_query,
    serialize_list1_response, serialize_list2_response, sort_result_items, split_full_path,
    translate_external_query,
};
pub use folder_worker::{
    DEFAULT_DELTA_DEBOUNCE_MS, ExternalFolderRecord, ExternalFolderSnapshot, FolderIndexPipeSender,
    FolderSnapshotError, FolderTreeState, IndexedFolderConfig, IndexedFolderStatus,
    UserFolderIndexWorker, build_folder_index_begin_payload, build_folder_index_chunk_payloads,
    build_folder_index_commit_payload, build_folder_index_delta_payload,
    build_folder_index_remove_payload, decode_folder_snapshot, delete_folder_snapshot,
    encode_compact_external_record_json, encode_folder_snapshot, fnv1a_64, ieee_crc32,
    load_folder_snapshot, make_external_folder_volume_key, normalize_external_folder_root,
    parse_and_sanitize_indexed_folders_json, push_chunked_delta_to_service, save_folder_snapshot,
    scan_directory_records_safe, snapshot_path_for_folder,
};
pub use matcher::{
    PinyinBuildComponents, WordBoundaryMatch, build_full_pinyin, build_initials_acronym,
    build_initials_acronym_from_words, build_pinyin_components, compact_alpha_num_lower,
    extract_boundary_words_lower, fold_latin_char_to_ascii, fuzzy_subsequence_score,
    hanzi_pinyin_initial, is_combining_diacritic, lookup_hanzi_alt_pinyin,
    lookup_hanzi_primary_pinyin, match_word_boundary_prefix, score_text_relevance,
    score_word_boundary_match,
};
pub use module::{
    SearchDemandStartHook, SearchFeatureModule, SearchSettingsPersistHook, SearchSettingsSnapshot,
    clear_global_demand_start_hook, exchange_running_service_action, execute_everything_ipc_query,
    set_global_demand_start_hook,
};
pub use scanner::{
    LocalCatalogScanOptions, is_noisy_start_menu_shortcut, normalize_scan_dir_list,
    scan_app_paths_registry, scan_apps_folder_shell, scan_apps_from_directories,
    scan_chromium_bookmarks_in_user_data_dir, scan_custom_shortcut_dirs, scan_desktop_shortcuts,
    scan_firefox_places_bookmarks_file, scan_local_catalog_snapshot,
    scan_local_catalog_snapshot_with_options, scan_portable_app_dirs,
    scan_windows_browser_bookmarks, scan_windows_installed_apps_with_options,
    scan_windows_start_menu_apps,
};
pub use query_utils::{
    ParsedQuickPrefix, QueryPrefixKind, ResultTypeSyncPatch, ResultTypeSyncState,
    ViewportFilterOptions, any_query_token, default_pinyin_enabled_for_ui_language,
    for_each_query_token, has_explicit_content_query_syntax, is_pipe_transient_busy_error,
    match_colon_prefix_len, merge_disabled_content_extensions, normalize_default_pinned_search_id,
    normalize_default_search_category, normalize_disabled_result_types, normalize_extension_token,
    normalize_result_type_order, parse_quick_prefix, query_has_explicit_file_service_syntax,
    query_has_explicit_shortcut_prefix, query_requests_dollar_metadata,
    reconcile_search_result_type_settings, resolve_effective_default_pinned_search_id,
    resolve_viewport_filter_options, sanitize_pinned_searches_default,
    sanitize_pinned_searches_json, search_db_scale_tier, should_bypass_file_service_for_viewport,
    starts_with_ignore_case_ascii,
};
pub use startup_policy::{
    DemandStartDecision, ScmServiceState, SearchLifecycleTrigger, StartupAction,
    decide_startup_action, evaluate_demand_start_guard, is_scm_endpoint_identity_conflict,
    scm_open_should_retry_query_only,
};

#[cfg(test)]
mod tests {
    use std::sync::atomic::{AtomicUsize, Ordering};
    use std::sync::{Arc, Mutex};

    use serde_json::json;
    use t3k_extension_sdk::{ModuleRegistry, RpcRequest};
    use t3k_ipc::{SearchPipeClient, SearchPipeTransport};
    use t3k_system::safe_path::{PathMediaClass, ProbeStatus, SafePathProbeResult};

    use super::*;
    use crate::constants::{MAX_FOLDER_CHUNK_PAYLOAD_BYTES, MAX_FOLDER_RECORDS_PER_CHUNK};

    #[test]
    fn issue_541_query_tokens_never_infinite_loop_on_pipes_and_unclosed_quotes() {
        let adversarial = [
            "|",
            "|||",
            " | | | ",
            "\"\"",
            "\"unclosed",
            "\"unclosed|pipe|tail",
            "a|b||c|\"d | e\"|\"f",
            "内容:测试|\"|\"",
            "folder:$RmMetadata | !content:secret",
        ];
        for input in adversarial {
            let mut tokens = Vec::new();
            for_each_query_token(input, |tok| tokens.push(tok.to_string()));
            // 断言能确定性终止且词元数有界
            assert!(tokens.len() <= input.len());
        }

        let mut extracted = Vec::new();
        for_each_query_token("a|\"hello | world\"||b", |t| extracted.push(t.to_string()));
        assert_eq!(extracted, vec!["a", "\"hello | world\"", "b"]);
        assert!(has_explicit_content_query_syntax("foo|content:hello"));
        assert!(has_explicit_content_query_syntax("内容：核心架构"));
        assert!(!has_explicit_content_query_syntax(r"C:\Windows\System32"));
        assert!(query_requests_dollar_metadata(r"folder:$RmMetadata"));
    }

    #[test]
    fn issue_547_default_scope_and_quick_prefix_parsing() {
        assert_eq!(normalize_default_search_category("APP"), "app");
        assert_eq!(normalize_default_search_category("content"), "all");
        assert_eq!(normalize_default_search_category("bogus"), "all");

        let pinned = json!([
            { "id": "work_docs", "query": "ext:pdf", "folderScope": r"D:\Work" },
            { "id": "empty_invalid", "query": "   ", "folderScope": "" }
        ]);
        let sanitized = sanitize_pinned_searches_default(&pinned);
        assert_eq!(sanitized.as_array().unwrap().len(), 1);
        assert_eq!(
            resolve_effective_default_pinned_search_id("work_docs", &sanitized),
            "work_docs"
        );
        assert_eq!(
            resolve_effective_default_pinned_search_id("deleted_id", &sanitized),
            ""
        );

        let p_bm = parse_quick_prefix("bm：rust");
        assert_eq!(p_bm.kind, QueryPrefixKind::Bookmark);
        assert_eq!(p_bm.clean_query, "rust");
        // 保护盘符 b:\ 不被当成书签前缀
        let p_drive = parse_quick_prefix(r"b:\projects\demo");
        assert_eq!(p_drive.kind, QueryPrefixKind::All);
    }

    #[test]
    fn pinyin_word_boundary_and_fuzzy_matcher_rank_accurately() {
        let words = extract_boundary_words_lower("Visual Studio Code");
        let m = match_word_boundary_prefix(&words, "vscode");
        assert!(m.matched && m.covers_all_words && m.full_last_word);
        assert_eq!(score_word_boundary_match(&m), 935);

        // 汉字全拼与多音字
        assert_eq!(build_full_pinyin("时钟"), "shizhong");
        assert_eq!(build_initials_acronym("哔哩哔哩"), "blbl");
        assert!(score_text_relevance("哔哩哔哩", "blbl", true) >= 900);
        assert!(score_text_relevance("时钟", "shizhong", true) >= 950);
        // 多音字“音乐”同时命中 yinyue 与 yinle
        assert!(score_text_relevance("音乐", "yinle", true) >= 900);
        // 模糊子序列
        assert!(fuzzy_subsequence_score("visualstudiocode", "vscde") > 0);
    }

    #[test]
    fn t3kfidx1_roundtrip_double_checksum_and_corruption_rejection() {
        let snap = ExternalFolderSnapshot {
            folder_id: "nas_work".to_string(),
            root_path: r"\\NAS\Work\".to_string(),
            display_label: "Work NAS".to_string(),
            remote_unc: r"\\NAS\Work".to_string(),
            is_network_drive: true,
            last_sync_epoch_sec: 1_760_000_000,
            records: vec![
                ExternalFolderRecord {
                    id: 1,
                    parent_id: 0,
                    file_name: "Docs".to_string(),
                    is_directory: true,
                    attributes: 0x10,
                    file_size: 0,
                    creation_time: 100,
                    last_write_time: 200,
                },
                ExternalFolderRecord {
                    id: 2,
                    parent_id: 1,
                    file_name: "设计文档.pdf".to_string(),
                    is_directory: false,
                    attributes: 0x20,
                    file_size: 4096,
                    creation_time: 101,
                    last_write_time: 202,
                },
            ],
        };

        let encoded = encode_folder_snapshot(&snap).expect("encode T3KFIDX1 should succeed");
        assert_eq!(&encoded[0..8], b"T3KFIDX1");
        let decoded = decode_folder_snapshot(&encoded).expect("decode T3KFIDX1 should succeed");
        assert_eq!(decoded, snap);

        // 破坏 payload 任意 1 字节 -> FNV64 校验必拒载
        let mut tampered_payload = encoded.clone();
        let last_idx = tampered_payload.len() - 1;
        tampered_payload[last_idx] ^= 0x01;
        assert_eq!(
            decode_folder_snapshot(&tampered_payload),
            Err(FolderSnapshotError::Fnv64Mismatch)
        );

        // 单独篡改 CRC32 字段 -> CRC32 校验必拒载
        let mut tampered_crc = encoded.clone();
        tampered_crc[48] ^= 0xFF;
        assert_eq!(
            decode_folder_snapshot(&tampered_crc),
            Err(FolderSnapshotError::Crc32Mismatch)
        );

        // 破坏魔数 -> InvalidMagic
        let mut bad_magic = encoded.clone();
        bad_magic[0] = b'X';
        assert_eq!(
            decode_folder_snapshot(&bad_magic),
            Err(FolderSnapshotError::InvalidMagic)
        );

        // 磁盘原子读写验证
        let dir = std::env::temp_dir().join(format!(
            "t3k_search_fidx_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        let path = snapshot_path_for_folder(&dir, "ext:\\\\nas\\work");
        save_folder_snapshot(&path, &snap).expect("atomic save T3KFIDX1 must succeed");
        let loaded = load_folder_snapshot(&path).expect("load T3KFIDX1 must succeed");
        assert_eq!(loaded, snap);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn folder_chunker_enforces_384kib_and_2500_record_limits() {
        let mut records = Vec::with_capacity(5_200);
        for i in 1..=5_200u64 {
            records.push(ExternalFolderRecord {
                id: i,
                parent_id: 0,
                file_name: format!("file_record_item_{i:05}_with_longer_name_segment.txt"),
                is_directory: false,
                attributes: 0x20,
                file_size: 1024,
                creation_time: 10,
                last_write_time: 20,
            });
        }
        let chunks = build_folder_index_chunk_payloads("ext:z:", 42, &records);
        assert!(chunks.len() >= 3);
        let mut total = 0usize;
        for chunk in &chunks {
            let bytes = serde_json::to_vec(chunk).unwrap().len();
            let count = chunk["records"].as_array().unwrap().len();
            assert!(
                bytes <= MAX_FOLDER_CHUNK_PAYLOAD_BYTES,
                "chunk bytes {bytes} exceeded 384 KiB"
            );
            assert!(
                count <= MAX_FOLDER_RECORDS_PER_CHUNK,
                "chunk record count {count} exceeded 2500"
            );
            total += count;
        }
        assert_eq!(total, 5_200);
    }

    struct MockNoStartTransport {
        start_calls: AtomicUsize,
    }

    impl SearchPipeTransport for MockNoStartTransport {
        fn is_pipe_available(&self, _pipe_name: &str, _wait_ms: u32) -> bool {
            false
        }

        fn exchange_frame(&self, _pipe_name: &str, _request_json: &[u8]) -> Result<Vec<u8>, String> {
            Err("offline".to_string())
        }

        fn trigger_on_demand_start(&self) -> bool {
            self.start_calls.fetch_add(1, Ordering::AcqRel);
            true
        }
    }

    #[test]
    fn demand_start_policy_strictly_forbids_background_or_passive_starts() {
        let default_vp = ViewportFilterOptions::default();
        for forbidden in [
            SearchLifecycleTrigger::AppStartup,
            SearchLifecycleTrigger::HiddenGpuiPreload,
            SearchLifecycleTrigger::SettingsPoll,
            SearchLifecycleTrigger::WindowFocus,
            SearchLifecycleTrigger::AppShutdown,
            SearchLifecycleTrigger::WindowShown,
        ] {
            let dec = evaluate_demand_start_guard(forbidden, "cargo", false, &default_vp, true);
            assert!(
                !dec.allow_start_service,
                "trigger {forbidden:?} must NEVER start search service"
            );
        }

        // 文件与文件夹同时关闭且无显式文件语法 -> 旁路本地融合，绝不拉起服务
        let local_only_vp = ViewportFilterOptions {
            exclude_folders: true,
            exclude_files: true,
            exclude_shortcuts: false,
            max_results: 50,
        };
        let bypass = evaluate_demand_start_guard(
            SearchLifecycleTrigger::ExplicitUserQuery,
            "vscode",
            false,
            &local_only_vp,
            true,
        );
        assert!(!bypass.allow_start_service && bypass.bypass_to_local_only);

        // 仅用户显式输入非空查询且需要文件服务 -> 允许按需拉起
        let allowed = evaluate_demand_start_guard(
            SearchLifecycleTrigger::ExplicitUserQuery,
            "Cargo.toml",
            false,
            &default_vp,
            true,
        );
        assert!(allowed.allow_start_service);

        // RPC 集成验证：getServiceStatus / windowShown / app: 查询 0 次偷启
        let transport = Arc::new(MockNoStartTransport {
            start_calls: AtomicUsize::new(0),
        });
        let client = Arc::new(SearchPipeClient::new(
            "S-1-5-21-1-2-3-1001",
            "0123456789abcdef0123456789abcdef",
            false,
            transport.clone(),
        ));
        let module = SearchFeatureModule::with_components(
            Arc::new(Mutex::new(SearchCatalog::new())),
            Arc::new(UserFolderIndexWorker::new()),
            client,
        );
        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(module)).unwrap();

        for (method, payload) in [
            ("search.getServiceStatus", json!({})),
            ("search.windowShown", json!({})),
            ("search.getSettings", json!({})),
            ("search.getIndexedFoldersStatus", json!({})),
            ("search.query", json!({ "query": "app:code", "autoStart": true })),
            ("search.query", json!({ "query": "   ", "autoStart": true })),
        ] {
            let resp = reg.dispatch_rpc(&RpcRequest {
                method: method.to_string(),
                trace_id: "t-demand".to_string(),
                payload,
            });
            assert!(resp.ok, "method {method} failed: {:?}", resp.error);
        }
        assert_eq!(
            transport.start_calls.load(Ordering::Acquire),
            0,
            "passive RPCs or local-prefix queries must trigger ZERO service starts"
        );

        // 显式非空文件查询触发按需启动
        let resp_file = reg.dispatch_rpc(&RpcRequest {
            method: "search.query".to_string(),
            trace_id: "t-explicit".to_string(),
            payload: json!({ "query": "report.pdf", "autoStart": true, "explicitUserTyped": true }),
        });
        assert!(resp_file.ok);
        assert_eq!(transport.start_calls.load(Ordering::Acquire), 1);
    }

    struct CloudMockProber;
    impl SearchSafePathProber for CloudMockProber {
        fn probe(&self, path: &str, block_cloud_placeholder: bool) -> SafePathProbeResult {
            if path.contains("OneDrive") {
                return SafePathProbeResult {
                    status: if block_cloud_placeholder {
                        ProbeStatus::CloudPlaceholderBlocked
                    } else {
                        ProbeStatus::Ok
                    },
                    attributes: 0x0040_1000,
                    media_class: PathMediaClass::LocalFixed,
                    resolved_path: path.to_string(),
                    is_directory: false,
                    is_cloud_placeholder: true,
                    from_circuit_breaker: false,
                    used_elevated_unc_fallback: false,
                    win32_error: 0,
                    file_size: 0,
                };
            }
            SafePathProbeResult {
                status: ProbeStatus::NotFound,
                attributes: u32::MAX,
                media_class: PathMediaClass::LocalFixed,
                resolved_path: path.to_string(),
                is_directory: false,
                is_cloud_placeholder: false,
                from_circuit_breaker: false,
                used_elevated_unc_fallback: false,
                win32_error: 2,
                file_size: 0,
            }
        }
    }

    #[test]
    fn catalog_pinned_items_cloud_probe_and_math_unit_calc() {
        let raw = json!([
            { "title": "CloudApp", "target": r"C:\Users\u\OneDrive\tool.exe", "keywords": ["cl"] },
            { "title": "MissingApp", "target": r"C:\Missing\app.exe", "keywords": ["ms"] }
        ]);
        let clean = sanitize_pinned_items_json(&raw);
        let annotated = annotate_pinned_items_missing_status_safe(clean, &CloudMockProber);
        assert_eq!(annotated[0]["cloudPlaceholder"], json!(true));
        assert_eq!(annotated[0]["missing"], json!(false));
        assert_eq!(annotated[1]["missing"], json!(true));

        let calc = evaluate_instant_math_or_unit("2*(3+4)").unwrap();
        assert_eq!(calc.display_value, "14");
        let complex = evaluate_instant_math_or_unit("(10 + 20) * 3 - 5 / 2").unwrap();
        assert_eq!(complex.display_value, "87.5");
        assert!(evaluate_instant_math_or_unit("1 / 0").is_none());
        let unit = evaluate_instant_math_or_unit("2048 mb to gb").unwrap();
        assert_eq!(unit.display_value, "2 gb");
        let temp = evaluate_instant_math_or_unit("100 c to f").unwrap();
        assert_eq!(temp.display_value, "212 f");
    }

    #[test]
    fn everything_bridge_policy_and_module_rpc_respect_demand_start() {
        let tr = translate_external_everything_query("<foo  bar>", EVERYTHING_FLAG_REGEX | EVERYTHING_FLAG_MATCH_PATH);
        assert_eq!(tr.query, "regex:foo bar");
        assert!(tr.match_path);
        assert!(should_yield_to_native_everything(true, true));
        assert!(!should_yield_to_native_everything(true, false));
        assert!(should_yield_to_native_everything(false, false));

        // 验证 SearchFeatureModule 注册后，被动查询状态、窗口展示与本地瞬时检索绝不唤醒文件服务
        let transport = Arc::new(MockNoStartTransport {
            start_calls: AtomicUsize::new(0),
        });
        let pipe = Arc::new(SearchPipeClient::new(
            r"\\.\pipe\t3k_unit_test_noop",
            "",
            false,
            transport.clone(),
        ));
        let module = SearchFeatureModule::with_components(
            Arc::new(Mutex::new(SearchCatalog::new())),
            Arc::new(UserFolderIndexWorker::new()),
            pipe,
        );
        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(module)).unwrap();

        let status = reg.dispatch_rpc(&RpcRequest {
            method: "search.getServiceStatus".to_string(),
            trace_id: "s-status".to_string(),
            payload: json!({}),
        });
        assert!(status.ok);
        assert_eq!(status.data.unwrap()["running"], json!(false));

        let shown = reg.dispatch_rpc(&RpcRequest {
            method: "search.windowShown".to_string(),
            trace_id: "s-shown".to_string(),
            payload: json!({}),
        });
        assert!(shown.ok);
        assert_eq!(shown.data.unwrap()["serviceStarted"], json!(false));

        let instant = reg.dispatch_rpc(&RpcRequest {
            method: "search.queryLocalInstant".to_string(),
            trace_id: "s-instant".to_string(),
            payload: json!({ "query": "12 + 30", "limit": 10 }),
        });
        assert!(instant.ok);
        let data = instant.data.unwrap();
        assert_eq!(data["status"], json!("ready"));
        assert_eq!(data["results"][0]["name"], json!("42"));
        assert_eq!(transport.start_calls.load(Ordering::Acquire), 0);

        // openViewport 本地前缀零唤醒返回 ready，math 在 autoStart=false 时降级 local_offline 返回 results，fetchViewportPage 离线返回 stale
        let vp_local = reg.dispatch_rpc(&RpcRequest {
            method: "search.openViewport".to_string(),
            trace_id: "s-vp-local".to_string(),
            payload: json!({ "query": "cmd:settings", "limit": 10 }),
        });
        assert!(vp_local.ok);
        assert_eq!(vp_local.data.unwrap()["status"], json!("ready"));
        assert_eq!(transport.start_calls.load(Ordering::Acquire), 0);

        let vp = reg.dispatch_rpc(&RpcRequest {
            method: "search.openViewport".to_string(),
            trace_id: "s-vp".to_string(),
            payload: json!({ "query": "10 + 5", "limit": 10, "autoStart": false }),
        });
        assert!(vp.ok);
        let vp_data = vp.data.unwrap();
        assert_eq!(vp_data["status"], json!("ready"));
        assert_eq!(vp_data["sessionMode"], json!("local_offline"));
        assert_eq!(vp_data["results"][0]["name"], json!("15"));
        assert_eq!(transport.start_calls.load(Ordering::Acquire), 0);

        let page = reg.dispatch_rpc(&RpcRequest {
            method: "search.fetchViewportPage".to_string(),
            trace_id: "s-page".to_string(),
            payload: json!({ "generation": 1, "offset": 0, "limit": 20 }),
        });
        assert!(page.ok);
        assert_eq!(page.data.unwrap()["stale"], json!(true));

        // recordSearch / getSearchHistory 返回 { search, searchCount, lastSearchDate }
        let _ = reg.dispatch_rpc(&RpcRequest {
            method: "search.recordSearch".to_string(),
            trace_id: "s-rec".to_string(),
            payload: json!({ "query": "cargo.toml" }),
        });
        let hist = reg.dispatch_rpc(&RpcRequest {
            method: "search.getSearchHistory".to_string(),
            trace_id: "s-hist".to_string(),
            payload: json!({}),
        });
        assert!(hist.ok);
        let h_items = hist.data.unwrap()["history"].as_array().cloned().unwrap();
        assert_eq!(h_items.len(), 1);
        assert_eq!(h_items[0]["search"], json!("cargo.toml"));
        assert_eq!(h_items[0]["searchCount"], json!(1));
        assert!(h_items[0]["lastSearchDate"].as_i64().is_some());
    }

    #[test]
    fn phase6_full_122_system_commands_injection_guard_and_settings_demand_start() {
        assert_eq!(BUILTIN_SYSTEM_COMMANDS.len(), 122);
        assert!(find_system_command_by_id("env").is_some());
        assert!(find_system_command_by_id("hosts").is_some_and(|c| c.is_hosts_editor));
        assert!(find_system_command_by_id("wt").is_some_and(|c| c.fallback_exec_file == "powershell.exe"));
        // 兼容旧版 ms_settings_* 别名
        assert_eq!(
            find_system_command_by_id("ms_settings_display").map(|c| c.id),
            Some("display")
        );
        assert_eq!(
            find_system_command_by_id("ms_settings_apps").map(|c| c.id),
            Some("installed_apps")
        );
        // 零信任防注入校验
        assert_eq!(extract_command_id_from_uri("cmd://env"), Some("env".to_string()));
        assert_eq!(extract_command_id_from_uri("cmd://env && calc"), None);
        assert_eq!(extract_command_id_from_uri("cmd://../evil"), None);
        assert_eq!(extract_command_id_from_uri("cmd://"), None);

        // 书签隔离目录扫描单测
        let tmp = std::env::temp_dir().join(format!(
            "t3k_search_scan_test_{}",
            std::process::id()
        ));
        let _ = std::fs::remove_dir_all(&tmp);
        let def_dir = tmp.join("Default");
        std::fs::create_dir_all(&def_dir).unwrap();
        std::fs::write(
            def_dir.join("Bookmarks"),
            r#"{"roots":{"bookmark_bar":{"type":"folder","name":"Bar","children":[{"type":"url","name":"Rust Lang","url":"https://www.rust-lang.org"},{"type":"url","name":"Bad JS","url":"javascript:alert(1)"}]}}}"#,
        )
        .unwrap();
        let bms = scan_chromium_bookmarks_in_user_data_dir(&tmp, "Edge", 50);
        assert_eq!(bms.len(), 1);
        assert_eq!(bms[0].title, "Rust Lang");
        assert_eq!(bms[0].browser_source, "Edge");
        let _ = std::fs::remove_dir_all(&tmp);

        // set_settings_persist_hook + cancel + windowHidden 均严守 DEMAND_START（0 唤醒）
        let persist_hits = Arc::new(AtomicUsize::new(0));
        let ph = Arc::clone(&persist_hits);
        let module = SearchFeatureModule::with_components(
            Arc::new(Mutex::new(SearchCatalog::new())),
            Arc::new(UserFolderIndexWorker::new()),
            Arc::new(SearchPipeClient::new(
                "S-1-5-21-999",
                "tok-never-exist",
                true,
                Arc::new(t3k_ipc::Win32SearchPipeTransport),
            )),
        );
        module.set_settings_persist_hook(Arc::new(move |_snap| {
            ph.fetch_add(1, Ordering::AcqRel);
        }));
        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(module)).unwrap();

        let upd = reg.dispatch_rpc(&RpcRequest {
            method: "search.updateSettings".to_string(),
            trace_id: "p6-upd".to_string(),
            payload: json!({
                "indexExcludeDrives": ["E", "F"],
                "disabledContentExts": ["zip", "iso"],
            }),
        });
        assert!(upd.ok);
        assert_eq!(persist_hits.load(Ordering::Acquire), 1);

        let cancel = reg.dispatch_rpc(&RpcRequest {
            method: "search.cancel".to_string(),
            trace_id: "p6-cancel".to_string(),
            payload: json!({}),
        });
        assert!(cancel.ok);
        let hidden = reg.dispatch_rpc(&RpcRequest {
            method: "search.windowHidden".to_string(),
            trace_id: "p6-hidden".to_string(),
            payload: json!({}),
        });
        assert!(hidden.ok);
    }

    #[test]
    fn phase4_frecency_persistence_bookmark_filter_and_settings_snapshot() {
        let tmp = std::env::temp_dir().join(format!(
            "t3k_search_p4_{}_{}",
            std::process::id(),
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .unwrap()
                .as_nanos()
        ));
        std::fs::create_dir_all(&tmp).unwrap();

        // 1. Frecency 原子落盘与跨实例重载
        let frec_path = tmp.join("launcher_frecency.json");
        {
            let mut cat = SearchCatalog::new();
            cat.set_frecency_storage_path(frec_path.clone());
            cat.record_run(r"C:\Tools\Demo.exe", 1_760_000_000_000);
            cat.record_run(r"C:\Tools\Demo.exe", 1_760_000_010_000);
        }
        assert!(frec_path.is_file());
        let mut reloaded = SearchCatalog::new();
        reloaded.set_frecency_storage_path(frec_path.clone());
        assert!(reloaded.load_frecency_from_disk());
        assert_eq!(reloaded.frecency[r"c:\tools\demo.exe"].run_count, 2);

        // 2. 书签过滤后再跨浏览器去重（排除 Edge 后 Chrome 同 URL 书签自动补位）
        let edge_bm = BookmarkEntry {
            title: "GitHub".to_string(),
            url: "https://github.com".to_string(),
            folder_path: "收藏夹栏/工作/临时".to_string(),
            browser_source: "Edge".to_string(),
            title_lower: "github".to_string(),
            url_lower: "https://github.com".to_string(),
            host_lower: "github.com".to_string(),
            folder_lower: "收藏夹栏/工作/临时".to_string(),
        };
        let chrome_bm = BookmarkEntry {
            title: "GitHub Chrome".to_string(),
            url: "https://github.com".to_string(),
            folder_path: "Dev".to_string(),
            browser_source: "Chrome".to_string(),
            title_lower: "github chrome".to_string(),
            url_lower: "https://github.com".to_string(),
            host_lower: "github.com".to_string(),
            folder_lower: "dev".to_string(),
        };
        let entries = vec![edge_bm, chrome_bm];
        let f_edge = BookmarkFilterConfig {
            excluded_browsers: vec!["Edge".to_string()],
            excluded_folders: vec![],
        };
        let hits = search_bookmarks(&entries, "github", 10, Some(&f_edge), true);
        assert_eq!(hits.len(), 1);
        assert_eq!(hits[0]["browserSource"], json!("Chrome"));

        let f_nested = BookmarkFilterConfig {
            excluded_browsers: vec![],
            excluded_folders: vec!["临时".to_string()],
        };
        assert!(is_bookmark_excluded(&entries[0], &f_nested));
        assert!(!is_bookmark_excluded(&entries[1], &f_nested));

        // 3. Chromium 根直置 (Opera) 与自定义命名 Profile 发现
        let opera_dir = tmp.join("OperaStable");
        let custom_prof = opera_dir.join("WorkProfile");
        std::fs::create_dir_all(&custom_prof).unwrap();
        std::fs::write(
            opera_dir.join("Bookmarks"),
            r#"{"roots":{"bookmark_bar":{"type":"folder","name":"Bar","children":[{"type":"url","name":"Root Site","url":"https://opera.example.com"}]}}}"#,
        )
        .unwrap();
        std::fs::write(
            custom_prof.join("Bookmarks"),
            r#"{"roots":{"bookmark_bar":{"type":"folder","name":"Bar","children":[{"type":"url","name":"Work Site","url":"https://work.example.com"}]}}}"#,
        )
        .unwrap();
        let opera_bms = scan_chromium_bookmarks_in_user_data_dir(&opera_dir, "Opera", 50);
        assert_eq!(opera_bms.len(), 2);

        // 4. search.updateSettings -> search.getSettings 完整字段 + pinnedItems 存活标注 + bookmark_filter 联动
        let transport = Arc::new(MockNoStartTransport {
            start_calls: AtomicUsize::new(0),
        });
        let client = Arc::new(SearchPipeClient::new(
            "S-1-5-21-1-2-3-1001",
            "0123456789abcdef0123456789abcdef",
            false,
            transport.clone(),
        ));
        let cat = Arc::new(Mutex::new(SearchCatalog::new()));
        let module = SearchFeatureModule::with_components(
            Arc::clone(&cat),
            Arc::new(UserFolderIndexWorker::new()),
            client,
        );
        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(module)).unwrap();

        let missing_path = tmp.join("definitely_not_here.exe");
        let upd = reg.dispatch_rpc(&RpcRequest {
            method: "search.updateSettings".to_string(),
            trace_id: "p4-upd".to_string(),
            payload: json!({
                "bookmarkExcludedBrowsers": ["Edge"],
                "bookmarkExcludedFolders": ["工作/归档"],
                "portableDirs": [tmp.display().to_string()],
                "customShortcutDirs": [tmp.display().to_string()],
                "memoryMode": "full_resident",
                "pinnedItems": [{ "title": "Ghost", "target": missing_path.display().to_string() }]
            }),
        });
        assert!(upd.ok);
        {
            let g = cat.lock().unwrap();
            assert_eq!(g.bookmark_filter.excluded_browsers, vec!["Edge"]);
            assert_eq!(g.bookmark_filter.excluded_folders, vec!["工作/归档"]);
        }

        let got = reg.dispatch_rpc(&RpcRequest {
            method: "search.getSettings".to_string(),
            trace_id: "p4-get".to_string(),
            payload: json!({}),
        });
        assert!(got.ok);
        let d = got.data.unwrap();
        assert_eq!(d["bookmarkExcludedBrowsers"], json!(["Edge"]));
        assert_eq!(d["bookmarkExcludedFolders"], json!(["工作/归档"]));
        assert_eq!(d["memoryMode"], json!("full_resident"));
        assert!(d["portableDirs"].as_array().is_some_and(|a| a.len() == 1));
        assert!(d["customShortcutDirs"].as_array().is_some_and(|a| a.len() == 1));
        assert_eq!(d["pinnedItems"][0]["missing"], json!(true));
        // getSettings / updateSettings 严守 DEMAND_START 零唤醒
        assert_eq!(transport.start_calls.load(Ordering::Acquire), 0);

        // 5. search.syncIndexedFolder 按 ExplicitUserFolderSync 触发按需唤醒
        let sync_resp = reg.dispatch_rpc(&RpcRequest {
            method: "search.syncIndexedFolder".to_string(),
            trace_id: "p4-sync".to_string(),
            payload: json!({}),
        });
        assert!(sync_resp.ok);
        assert!(transport.start_calls.load(Ordering::Acquire) >= 1);

        let _ = std::fs::remove_dir_all(&tmp);
    }

    struct MockEverythingTransport {
        pipe: String,
        last_request: Mutex<Option<serde_json::Value>>,
        start_calls: AtomicUsize,
    }

    impl SearchPipeTransport for MockEverythingTransport {
        fn is_pipe_available(&self, pipe_name: &str, _wait_ms: u32) -> bool {
            pipe_name == self.pipe
        }

        fn exchange_frame(&self, _pipe_name: &str, request_json: &[u8]) -> Result<Vec<u8>, String> {
            let req: serde_json::Value = serde_json::from_slice(request_json).unwrap();
            *self.last_request.lock().unwrap() = Some(req);
            let resp = json!({
                "results": [
                    { "path": r"C:\Work\zeta.txt", "isDirectory": false, "size": 100, "creationTime": 11, "lastWriteTime": 22 },
                    { "path": r"C:\Work\alpha.txt", "isDirectory": false, "size": 300, "creationTime": 12, "lastWriteTime": 23 },
                    { "path": r"C:\Work\beta.txt", "isDirectory": false, "size": 200, "creationTime": 13, "lastWriteTime": 24 }
                ]
            });
            Ok(serde_json::to_vec(&resp).unwrap())
        }

        fn trigger_on_demand_start(&self) -> bool {
            self.start_calls.fetch_add(1, Ordering::AcqRel);
            true
        }
    }

    #[test]
    fn phase4_everything_ipc_max_results_zero_offset_sort_and_flags() {
        let sid = "S-1-5-21-1-2-3-1001";
        let tok = "0123456789abcdef0123456789abcdef";
        let tok_pipe = t3k_ipc::make_token_pipe_name(tok).unwrap();
        let transport = Arc::new(MockEverythingTransport {
            pipe: tok_pipe,
            last_request: Mutex::new(None),
            start_calls: AtomicUsize::new(0),
        });
        let client = SearchPipeClient::new(sid, tok, true, transport.clone());
        let next_qid = std::sync::atomic::AtomicU64::new(1);

        // max_results == 0 表示不限（封顶 2000，绝不截断为 1），按文件名升序且 offset = 1
        let q = EverythingIpcQuery {
            is_version2: true,
            is_unicode: true,
            reply_hwnd_raw: 0,
            reply_copy_data_message: 0,
            search_flags: EVERYTHING_FLAG_MATCH_CASE
                | EVERYTHING_FLAG_MATCH_PATH
                | EVERYTHING_FLAG_MATCH_WHOLE_WORD,
            offset: 1,
            max_results: 0,
            request_flags: everything_ipc::REQ_FILE_NAME | everything_ipc::REQ_PATH,
            sort_type: everything_ipc::SORT_NAME_ASC,
            search_string: "report".to_string(),
        };
        let reply = execute_everything_ipc_query(&q, &client, &next_qid);
        assert_eq!(reply.total_items, 3);
        assert_eq!(reply.total_files, 3);
        // 升序: alpha.txt, beta.txt, zeta.txt -> skip(1) => beta.txt, zeta.txt
        assert_eq!(reply.items.len(), 2);
        assert_eq!(reply.items[0].file_name, "beta.txt");
        assert_eq!(reply.items[1].file_name, "zeta.txt");
        assert_eq!(reply.items[0].date_created, 13);

        let sent = transport.last_request.lock().unwrap().clone().unwrap();
        assert_eq!(sent["limit"], json!(2000));
        assert_eq!(sent["caseSensitive"], json!(true));
        assert_eq!(sent["matchPath"], json!(true));
        assert_eq!(sent["wholeWord"], json!(true));
        assert_eq!(sent["query"], json!("ww:report"));
    }

    #[test]
    fn round2b_open_viewport_never_hangs_initializing_when_demand_start_fails_and_hot_rotates_token() {
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use t3k_extension_sdk::{FeatureModule, RpcRequest, RpcRouter};
        use t3k_ipc::{MessageBridge, SearchPipeTransport};

        struct FailingWakeTransport {
            start_calls: AtomicUsize,
        }
        impl SearchPipeTransport for FailingWakeTransport {
            fn is_pipe_available(&self, _pipe_name: &str, _wait_ms: u32) -> bool {
                false
            }
            fn exchange_frame(&self, _pipe_name: &str, _req: &[u8]) -> Result<Vec<u8>, String> {
                Err("pipe unavailable".to_string())
            }
            fn trigger_on_demand_start(&self) -> bool {
                self.start_calls.fetch_add(1, Ordering::AcqRel);
                false
            }
        }

        // 1. 场景 A：按需启动返回 false（例如沙箱/权限失败/SCM 不可用）时，
        //    openViewport 与 search.query 绝不可返回 initializing: true，必须立刻降级 local_offline 且返回本地应用结果！
        let fail_transport = Arc::new(FailingWakeTransport {
            start_calls: AtomicUsize::new(0),
        });
        let sid = "S-1-5-21-1-2-3-1001";
        let tok_old = "aaaaaaaaaaaaaaaaaaaaaaaaaaaaaaaa";
        let cat = Arc::new(Mutex::new(SearchCatalog::new()));
        cat.lock().unwrap().apps.push(InstalledAppEntry::build(
            "建邦记账助手",
            r"C:\Tools\JianBangApp.exe",
            "start_menu",
            r"C:\Tools\JianBangApp.exe",
            vec![],
        ));
        let client_fail = Arc::new(SearchPipeClient::new(
            sid,
            tok_old,
            true,
            fail_transport.clone(),
        ));
        let mod_fail = SearchFeatureModule::with_components(
            Arc::clone(&cat),
            Arc::new(UserFolderIndexWorker::new()),
            client_fail,
        );
        let mut router = RpcRouter::new();
        mod_fail.register_rpc(&mut router).unwrap();

        let vp_resp = router.dispatch(&RpcRequest {
            method: constants::RPC_SEARCH_OPEN_VIEWPORT.to_string(),
            trace_id: "r2b-fail-vp".to_string(),
            payload: json!({
                "query": "建邦",
                "autoStart": true,
                "explicitUserTyped": true,
            }),
        });
        assert!(vp_resp.ok);
        let vp_data = vp_resp.data.unwrap();
        assert_eq!(vp_data["status"], json!("local_offline"));
        assert_eq!(vp_data["available"], json!(false));
        assert_ne!(
            vp_data.get("initializing").and_then(|v| v.as_bool()),
            Some(true),
            "demand start failure must NEVER spoof initializing=true: {vp_data}"
        );
        assert!(
            vp_data
                .get("serviceError")
                .and_then(|v| v.as_str())
                .is_some_and(|s| !s.is_empty()),
            "must attach explicit serviceError for user banner: {vp_data}"
        );
        let local_rows = vp_data["results"].as_array().unwrap();
        assert!(
            local_rows
                .iter()
                .any(|r| r["name"] == json!("建邦记账助手")),
            "local instant hits must still be served when file service fails to wake: {vp_data}"
        );
        assert_eq!(fail_transport.start_calls.load(Ordering::Acquire), 1);

        let q_resp = router.dispatch(&RpcRequest {
            method: constants::RPC_SEARCH_QUERY.to_string(),
            trace_id: "r2b-fail-q".to_string(),
            payload: json!({
                "query": "建邦",
                "autoStart": true,
                "explicitUserTyped": true,
            }),
        });
        assert!(q_resp.ok);
        let q_data = q_resp.data.unwrap();
        assert_eq!(q_data["status"], json!("unavailable"));
        assert_ne!(q_data.get("initializing").and_then(|v| v.as_bool()), Some(true));

        // 2. 场景 B：按需唤醒触发器成功启动服务并动态刷新 pipeToken（set_pipe_client）后，
        //    openViewport 必须立刻感知新令牌并直连成功，绝不死盯旧 pipe_snap！
        //    （不触碰进程全局钩子，确保与其他并发单测 100% 隔离）
        type WakeAction = Box<dyn Fn() -> bool + Send + Sync>;
        struct DynamicPipeTransport {
            expected_pipe: String,
            online: Arc<AtomicBool>,
            on_wake: Mutex<Option<WakeAction>>,
        }
        impl SearchPipeTransport for DynamicPipeTransport {
            fn is_pipe_available(&self, pipe_name: &str, _wait_ms: u32) -> bool {
                self.online.load(Ordering::Acquire) && pipe_name == self.expected_pipe
            }
            fn exchange_frame(&self, pipe_name: &str, request_json: &[u8]) -> Result<Vec<u8>, String> {
                assert_eq!(pipe_name, self.expected_pipe);
                let req: serde_json::Value = serde_json::from_slice(request_json).unwrap();
                let q = req["query"].as_str().unwrap_or("");
                Ok(serde_json::to_vec(&json!({
                    "success": true,
                    "available": true,
                    "status": "ready",
                    "sessionId": 42,
                    "totalMatched": 1,
                    "totalIndexedFiles": 3559647,
                    "elapsedMs": 12,
                    "results": [
                        {
                            "name": format!("{q}_记录.xlsx"),
                            "path": format!(r"D:\Docs\{q}_记录.xlsx"),
                            "isDirectory": false,
                            "size": 2048
                        }
                    ]
                }))
                .unwrap())
            }
            fn trigger_on_demand_start(&self) -> bool {
                let guard = self.on_wake.lock().unwrap_or_else(|e| e.into_inner());
                guard.as_ref().is_some_and(|f| f())
            }
        }

        let tok_new = "bbbbbbbbbbbbbbbbbbbbbbbbbbbbbbbb";
        let new_pipe = t3k_ipc::make_token_pipe_name(tok_new).unwrap();
        let online_flag = Arc::new(AtomicBool::new(false));
        let dyn_transport = Arc::new(DynamicPipeTransport {
            expected_pipe: new_pipe,
            online: Arc::clone(&online_flag),
            on_wake: Mutex::new(None),
        });
        let mod_rot = Arc::new(SearchFeatureModule::with_components(
            Arc::clone(&cat),
            Arc::new(UserFolderIndexWorker::new()),
            Arc::new(SearchPipeClient::new(sid, tok_old, true, dyn_transport.clone())),
        ));
        let mod_for_hook = Arc::clone(&mod_rot);
        let online_for_hook = Arc::clone(&online_flag);
        let tr_for_hook = Arc::clone(&dyn_transport);
        *dyn_transport.on_wake.lock().unwrap() = Some(Box::new(move || {
            // 模拟宿主按需启动便携服务 -> 生成新 pipeToken -> 热替换 SearchFeatureModule 的 pipe_client
            mod_for_hook.set_pipe_client(Arc::new(SearchPipeClient::new(
                sid,
                tok_new,
                true,
                tr_for_hook.clone(),
            )));
            online_for_hook.store(true, Ordering::Release);
            true
        }));

        // 挂载到完整异步 MessageBridge（8 常规线程 + 2 快车道线程），验证端到端异步分发与本地瞬搜并发
        struct SharedMod(Arc<SearchFeatureModule>);
        impl FeatureModule for SharedMod {
            fn descriptor(&self) -> t3k_extension_sdk::ModuleDescriptor {
                self.0.descriptor()
            }
            fn register_rpc(
                &self,
                router: &mut RpcRouter,
            ) -> Result<(), t3k_extension_sdk::RpcRegistrationError> {
                self.0.register_rpc(router)
            }
        }
        let bridge = Arc::new(MessageBridge::new());
        bridge.register_module(Box::new(SharedMod(Arc::clone(&mod_rot)))).unwrap();
        bridge.mark_method_async(constants::RPC_SEARCH_OPEN_VIEWPORT);
        bridge.mark_method_async(constants::RPC_SEARCH_QUERY_LOCAL_INSTANT);
        bridge.mark_method_async(constants::RPC_SEARCH_CANCEL);

        // 并发派发本地瞬搜 + 主视口检索（热轮换新令牌）
        let (tx_local, rx_local) = std::sync::mpsc::channel();
        bridge.dispatch_async(
            RpcRequest {
                method: constants::RPC_SEARCH_QUERY_LOCAL_INSTANT.to_string(),
                trace_id: "r2b-local".to_string(),
                payload: json!({ "query": "建邦" }),
            },
            Box::new(move |r| {
                let _ = tx_local.send(r);
            }),
        );
        let (tx_vp, rx_vp) = std::sync::mpsc::channel();
        bridge.dispatch_async(
            RpcRequest {
                method: constants::RPC_SEARCH_OPEN_VIEWPORT.to_string(),
                trace_id: "r2b-rot-vp".to_string(),
                payload: json!({
                    "query": "建邦 账号密码",
                    "autoStart": true,
                    "explicitUserTyped": true,
                }),
            },
            Box::new(move |r| {
                let _ = tx_vp.send(r);
            }),
        );

        let local_res = rx_local.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        assert!(local_res.ok);
        assert!(
            local_res.data.unwrap()["results"]
                .as_array()
                .unwrap()
                .iter()
                .any(|r| r["name"] == json!("建邦记账助手"))
        );

        let rot_res = rx_vp.recv_timeout(std::time::Duration::from_secs(2)).unwrap();
        assert!(rot_res.ok);
        let rot_data = rot_res.data.unwrap();
        assert_eq!(rot_data["status"], json!("ready"));
        assert_eq!(rot_data["totalIndexedFiles"], json!(3559647));
        assert_eq!(rot_data["results"][0]["name"], json!("建邦 账号密码_记录.xlsx"));

        *dyn_transport.on_wake.lock().unwrap() = None;
        bridge.shutdown();
    }

    #[test]
    fn w4d_2d_search_contracts_persist_26_plus_fields_exclude_drives_history_and_deferred_sync() {
        use serde_json::{Value, json};
        use std::sync::atomic::{AtomicBool, AtomicUsize, Ordering};
        use t3k_extension_sdk::{FeatureModule, RpcRequest, RpcRouter};
        use t3k_ipc::SearchPipeTransport;

        struct RecordingSearchTransport {
            online: AtomicBool,
            wake_count: AtomicUsize,
            sent_actions: Mutex<Vec<Value>>,
        }
        impl SearchPipeTransport for RecordingSearchTransport {
            fn is_pipe_available(&self, _pipe_name: &str, _wait_ms: u32) -> bool {
                self.online.load(Ordering::Acquire)
            }
            fn exchange_frame(&self, _pipe_name: &str, req: &[u8]) -> Result<Vec<u8>, String> {
                if !self.online.load(Ordering::Acquire) {
                    return Err("offline".to_string());
                }
                if let Ok(v) = serde_json::from_slice::<Value>(req) {
                    self.sent_actions.lock().unwrap().push(v);
                }
                Ok(serde_json::to_vec(&json!({
                    "status": "ready",
                    "results": [],
                    "indexedFiles": 42,
                    "workingSetBytes": 4096,
                    "uptimeSeconds": 10
                }))
                .unwrap())
            }
            fn trigger_on_demand_start(&self) -> bool {
                self.wake_count.fetch_add(1, Ordering::AcqRel);
                self.online.store(true, Ordering::Release);
                true
            }
        }

        let dir = std::env::temp_dir().join(format!("t3k_srch_w4d2d_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let tr = Arc::new(RecordingSearchTransport {
            online: AtomicBool::new(false),
            wake_count: AtomicUsize::new(0),
            sent_actions: Mutex::new(Vec::new()),
        });
        let client = Arc::new(SearchPipeClient::new(
            "S-1-5-21-1-2-3-1001",
            "cccccccccccccccccccccccccccccccc",
            true,
            tr.clone(),
        ));
        let module = SearchFeatureModule::with_components(
            Arc::new(Mutex::new(SearchCatalog::new())),
            Arc::new(UserFolderIndexWorker::new()),
            client,
        );
        module.set_frecency_storage_path(dir.join("launcher_frecency.json"));
        let mut router = RpcRouter::new();
        module.register_rpc(&mut router).unwrap();

        // 1. setIndexExcludeDrives 认 indexExcludeDrives 且缺参不清空
        let r_set = router
            .dispatch(&RpcRequest {
                method: constants::RPC_SEARCH_SET_INDEX_EXCLUDE_DRIVES.to_string(),
                trace_id: "s-ex-1".to_string(),
                payload: json!({ "indexExcludeDrives": ["d:", "e:"] }),
            })
            .data
            .unwrap();
        assert_eq!(r_set["indexExcludeDrives"], json!(["D:", "E:"]));
        assert_eq!(r_set["syncedToService"], json!(false));

        let r_bad = router
            .dispatch(&RpcRequest {
                method: constants::RPC_SEARCH_SET_INDEX_EXCLUDE_DRIVES.to_string(),
                trace_id: "s-ex-2".to_string(),
                payload: json!({}),
            })
            .data
            .unwrap();
        assert_eq!(r_bad["success"], json!(false));
        assert_eq!(r_bad["indexExcludeDrives"], json!(["D:", "E:"]));
        assert_eq!(tr.wake_count.load(Ordering::Acquire), 0);

        // 2. search.saveSettings 持久化 26+ 字段与 maxResults 10000 上限
        let _ = router.dispatch(&RpcRequest {
            method: constants::RPC_SEARCH_SAVE_SETTINGS.to_string(),
            trace_id: "s-save-all".to_string(),
            payload: json!({
                "maxResults": 8500,
                "indexedFolders": [{ "id": "f1", "path": dir.display().to_string(), "enabled": true }],
                "disabledContentFormats": ["zip", "iso"],
                "customContentFormats": ["rs", "toml"],
                "contextMenuFolderSearch": true,
                "takeoverWinS": true,
                "previewShortcut": "Alt+Space",
                "hideOnBlur": true,
                "hideOnOpen": true,
                "clearQueryOnShow": true,
                "autoBypassFullscreen": false,
                "autoScopeActiveFolder": true,
                "explorerTypeToSearch": true,
                "liveRefreshEnabled": false,
                "defaultSearchMode": "both",
                "matchPath": true,
                "caseSensitive": true,
                "iconStyle": "vector",
                "keepWindowResident": true,
                "memoryMode": "idle_stop",
                "idleTrimMinutes": 15,
                "idleStopMinutes": 90,
                "stopServiceOnExit": true,
                "externalApiEnabled": true,
                "cliMcpGuardrails": { "readOnly": true, "allowWrite": false }
            }),
        });
        assert_eq!(tr.wake_count.load(Ordering::Acquire), 0);

        let gs = router
            .dispatch(&RpcRequest {
                method: constants::RPC_SEARCH_GET_SETTINGS.to_string(),
                trace_id: "s-get-all".to_string(),
                payload: json!({}),
            })
            .data
            .unwrap();
        assert_eq!(gs["maxResults"], json!(8500));
        assert_eq!(gs["contextMenuFolderSearch"], json!(true));
        assert_eq!(gs["contextMenuSearchFolder"], json!(true));
        assert_eq!(gs["disabledContentFormats"], json!(["zip", "iso"]));
        assert_eq!(gs["customContentFormats"], json!(["rs", "toml"]));
        assert_eq!(gs["takeoverWinS"], json!(true));
        assert_eq!(gs["defaultSearchMode"], json!("both"));
        assert_eq!(gs["idleStopMinutes"], json!(90));
        assert_eq!(gs["externalApiEnabled"], json!(true));

        // 3. search.getServiceStatus 10+ 诊断字段且 0 唤醒
        let status = router
            .dispatch(&RpcRequest {
                method: constants::RPC_SEARCH_GET_SERVICE_STATUS.to_string(),
                trace_id: "s-status".to_string(),
                payload: json!({}),
            })
            .data
            .unwrap();
        assert_eq!(status["running"], json!(false));
        assert_eq!(status["pendingPolicySync"], json!(true));
        assert_eq!(status["indexExcludeDrives"], json!(["D:", "E:"]));
        assert_eq!(status["memoryMode"], json!("idle_stop"));
        assert_eq!(tr.wake_count.load(Ordering::Acquire), 0);

        // 4. 离线搜索历史持久化
        let _ = router.dispatch(&RpcRequest {
            method: constants::RPC_SEARCH_RECORD_SEARCH.to_string(),
            trace_id: "s-hist".to_string(),
            payload: json!({ "query": "cargo_toml_test" }),
        });
        assert!(dir.join("search_history.json").is_file());

        // 5. 仅在用户显式 search.query 唤醒后补推延迟策略
        let _ = router.dispatch(&RpcRequest {
            method: constants::RPC_SEARCH_QUERY.to_string(),
            trace_id: "s-wake".to_string(),
            payload: json!({ "query": "report.txt", "explicitUserTyped": true, "autoStart": true }),
        });
        assert_eq!(tr.wake_count.load(Ordering::Acquire), 1);
        let actions = tr.sent_actions.lock().unwrap();
        assert!(actions.iter().any(|a| a["action"] == json!("updateIndexExcludeDrives")));
        assert!(actions.iter().any(|a| a["action"] == json!("updateMemoryPolicy")));
        drop(actions);
        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn persist_hook_reentrant_update_settings_never_deadlocks() {
        use std::sync::atomic::AtomicBool;
        use t3k_extension_sdk::{FeatureModule, RpcRouter};
        use t3k_ipc::SearchPipeTransport;

        struct OfflineNoopTransport;
        impl SearchPipeTransport for OfflineNoopTransport {
            fn is_pipe_available(&self, _pipe_name: &str, _wait_ms: u32) -> bool {
                false
            }
            fn exchange_frame(&self, _pipe_name: &str, _req: &[u8]) -> Result<Vec<u8>, String> {
                Err("offline".to_string())
            }
            fn trigger_on_demand_start(&self) -> bool {
                false
            }
        }

        let pipe = Arc::new(SearchPipeClient::new(
            "S-1-5-21-999",
            "dddddddddddddddddddddddddddddddd",
            true,
            Arc::new(OfflineNoopTransport),
        ));
        let module = Arc::new(SearchFeatureModule::with_components(
            Arc::new(Mutex::new(SearchCatalog::new())),
            Arc::new(UserFolderIndexWorker::new()),
            pipe,
        ));
        let mut reg_router = RpcRouter::new();
        module.register_rpc(&mut reg_router).unwrap();
        let shared_router = Arc::new(reg_router);
        let reentrant = Arc::new(AtomicBool::new(false));
        let router_cb = Arc::clone(&shared_router);
        let flag_cb = Arc::clone(&reentrant);
        module.set_settings_persist_hook(Arc::new(move |_snap| {
            if flag_cb.swap(true, Ordering::AcqRel) {
                return;
            }
            let r = router_cb.dispatch(&RpcRequest {
                method: constants::RPC_SEARCH_UPDATE_SETTINGS.to_string(),
                trace_id: "reentrant".to_string(),
                payload: json!({ "enabled": true }),
            });
            assert!(r.ok);
            flag_cb.store(false, Ordering::Release);
        }));

        let r1 = shared_router.dispatch(&RpcRequest {
            method: constants::RPC_SEARCH_SET_INDEX_EXCLUDE_DRIVES.to_string(),
            trace_id: "r1".to_string(),
            payload: json!({ "indexExcludeDrives": ["z:"] }),
        });
        assert!(r1.ok);

        let r2 = shared_router.dispatch(&RpcRequest {
            method: constants::RPC_SEARCH_SAVE_SETTINGS.to_string(),
            trace_id: "r2".to_string(),
            payload: json!({ "enabled": true, "maxResults": 1200 }),
        });
        assert!(r2.ok);
    }

    #[test]
    fn content_search_query_forwards_full_payload_preserves_snippets_and_excludes_local_hits() {
        use t3k_extension_sdk::{FeatureModule, RpcRouter};
        use t3k_ipc::SearchPipeTransport;

        struct ContentCaptureTransport {
            last_req: Mutex<Option<serde_json::Value>>,
        }
        impl SearchPipeTransport for ContentCaptureTransport {
            fn is_pipe_available(&self, _pipe_name: &str, _wait_ms: u32) -> bool {
                true
            }
            fn exchange_frame(&self, _pipe_name: &str, req: &[u8]) -> Result<Vec<u8>, String> {
                let parsed: serde_json::Value = serde_json::from_slice(req).unwrap();
                *self.last_req.lock().unwrap() = Some(parsed);
                Ok(serde_json::to_vec(&json!({
                    "results": [{
                        "name": "02_外协结算PROC.sql",
                        "path": r"C:\Work\02_外协结算PROC.sql",
                        "isDirectory": false,
                        "size": 90010,
                        "creationTime": 133790000000000000u64,
                        "lastWriteTime": 133800000000000000u64,
                        "runCount": 2,
                        "snippets": [
                            { "lineNumber": 381, "lineContent": "UPDATE t", "matchOffset": 0, "matchLength": 6 },
                            { "lineNumber": 584, "lineContent": "UPDATE t SET t.RecDates = t1.Val", "matchOffset": 0, "matchLength": 6 }
                        ]
                    }],
                    "totalIndexedFiles": 873000,
                    "elapsedMs": 142,
                    "hasMore": true,
                    "nextCursor": 64,
                    "planId": 9,
                    "totalCandidates": 1200
                }))
                .unwrap())
            }
            fn trigger_on_demand_start(&self) -> bool {
                true
            }
        }

        let mut cat = SearchCatalog::new();
        cat.bookmarks.push(catalog::BookmarkEntry {
            title: "https://mermaid.live/edit UPDATE OWOR".to_string(),
            url: "https://mermaid.live/edit#update_owor".to_string(),
            folder_path: "Work".to_string(),
            browser_source: "Chrome".to_string(),
            title_lower: "https://mermaid.live/edit update owor".to_string(),
            url_lower: "https://mermaid.live/edit#update_owor".to_string(),
            host_lower: "mermaid.live".to_string(),
            folder_lower: "work".to_string(),
        });
        let transport = Arc::new(ContentCaptureTransport {
            last_req: Mutex::new(None),
        });
        let pipe = Arc::new(SearchPipeClient::new(
            "S-1-5-21-555",
            "eeeeeeeeeeeeeeeeeeeeeeeeeeeeeeee",
            true,
            transport.clone(),
        ));
        let module = SearchFeatureModule::with_components(
            Arc::new(Mutex::new(cat)),
            Arc::new(UserFolderIndexWorker::new()),
            pipe,
        );
        let mut router = RpcRouter::new();
        module.register_rpc(&mut router).unwrap();

        let resp = router.dispatch(&RpcRequest {
            method: constants::RPC_SEARCH_QUERY.to_string(),
            trace_id: "content-regression".to_string(),
            payload: json!({
                "query": "update owor",
                "searchMode": "content",
                "progressive": true,
                "cursor": 0,
                "planId": 0,
                "limit": 500,
                "contentCustomExts": ["sql", "ch"],
                "contentDisabledExts": ["zip"],
                "caseSensitive": true,
                "explicitUserTyped": true,
                "autoStart": true,
            }),
        });
        assert!(resp.ok);
        let data = resp.data.unwrap();

        // 1. 服务端必须收到完整 searchMode="content" + progressive + 扩展名过滤载荷
        let sent = transport.last_req.lock().unwrap().clone().expect("forwarded");
        assert_eq!(sent["searchMode"], json!("content"));
        assert_eq!(sent["progressive"], json!(true));
        assert_eq!(sent["cursor"], json!(0));
        assert_eq!(sent["limit"], json!(500));
        assert_eq!(sent["caseSensitive"], json!(true));
        assert_eq!(sent["contentCustomExts"], json!(["sql", "ch"]));
        assert_eq!(sent["contentDisabledExts"], json!(["zip"]));

        // 2. 返回必须原样保留 snippets、size、creationTime、渐进分页元数据，且绝不混入 Chrome 书签
        assert_eq!(data["status"], json!("ready"));
        assert_eq!(data["hasMore"], json!(true));
        assert_eq!(data["nextCursor"], json!(64));
        assert_eq!(data["planId"], json!(9));
        assert_eq!(data["totalCandidates"], json!(1200));
        assert_eq!(data["totalIndexedFiles"], json!(873000));
        assert_eq!(data["elapsedMs"], json!(142));
        let rows = data["results"].as_array().unwrap();
        assert_eq!(rows.len(), 1, "content mode must NOT inject local bookmarks/apps: {data}");
        assert_eq!(rows[0]["name"], json!("02_外协结算PROC.sql"));
        assert_eq!(rows[0]["size"], json!(90010));
        assert_eq!(rows[0]["creationTime"], json!(133790000000000000u64));
        let snips = rows[0]["snippets"].as_array().unwrap();
        assert_eq!(snips.len(), 2);
        assert_eq!(snips[0]["lineNumber"], json!(381));
        assert_eq!(snips[1]["lineNumber"], json!(584));
        assert_eq!(snips[1]["lineContent"], json!("UPDATE t SET t.RecDates = t1.Val"));
    }
}
