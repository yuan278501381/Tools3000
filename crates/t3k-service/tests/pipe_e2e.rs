//! 全量 25 Action 路由、初始化白名单、外部只读纵深防线，以及真实 Win32 自回环 Named Pipe 端到端集成测试。
//!
//! 所有测试仅使用进程独占随机临时目录与随机 32-hex 隔离命名管道，绝不触碰生产服务或生产数据库。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::Ordering;
use std::time::{Duration, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use t3k_service::ipc::auth::{PipeClientAuthSession, query_current_process_user_sid};
use t3k_service::ipc::dispatch::{
    ServiceRuntimeState, dispatch_pipe_request, is_action_allowed_during_init,
};
use t3k_service::ipc::protocol::make_token_pipe_name;
use t3k_service::ipc::server::{NamedPipeServerHandle, PipeListenerConfig, exchange_pipe_json};
use t3k_service::lifecycle::scm::ScmStatusController;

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
            "t3k_svc_e2e_{tag}_{}_{ts}",
            std::process::id()
        ));
        fs::create_dir_all(&path).expect("create temp e2e dir");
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

fn unique_test_token() -> String {
    let ts = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id() as u128;
    format!("{:032x}", (ts ^ (pid << 64)).wrapping_mul(0x9e37_79b9_7f4a_7c15))
}

#[test]
fn init_whitelist_and_external_readonly_action_guard() {
    let tmp = TempDirGuard::new("init_guard");
    let scm = Arc::new(ScmStatusController::new());
    let state = Arc::new(ServiceRuntimeState::new(
        Some(tmp.path().join("Tools3000.db")),
        scm,
    ));
    let auth = PipeClientAuthSession::synthetic_for_test(
        "S-1-5-21-1-2-3-1001",
        true,
        r"C:\Users\",
        r"C:\Users\Tester\",
    );

    // 初始化阶段白名单验证
    assert!(is_action_allowed_during_init("getDbStats"));
    assert!(is_action_allowed_during_init("cancel"));
    assert!(is_action_allowed_during_init("folderIndexStatus"));
    assert!(!is_action_allowed_during_init("openViewport"));

    // 未就绪时普通搜索必须返回 initializing: true / available: false
    let init_search = dispatch_pipe_request(&state, r#"{"query":"hello"}"#, &auth);
    assert_eq!(
        init_search.get("initializing").and_then(Value::as_bool),
        Some(true)
    );
    assert_eq!(init_search.get("available").and_then(Value::as_bool), Some(false));

    // 未就绪时白名单 action 正常响应
    let stats = dispatch_pipe_request(&state, r#"{"action":"getDbStats"}"#, &auth);
    assert_eq!(stats.get("success").and_then(Value::as_bool), Some(true));

    // 切换就绪后验证全部外部只读写拦截
    state.parsers_assembled.store(true, Ordering::Release);
    state.search_index_ready.store(true, Ordering::Release);

    for forbidden in [
        "shutdown",
        "saveSnapshot",
        "rebuild",
        "clearSearchHistory",
        "removeSearchHistory",
        "recordSearch",
        "recordRun",
        "updateMemoryPolicy",
        "trimMemory",
        "updateIndexExcludeDrives",
        "folderIndexBegin",
        "folderIndexCommit",
        "folderIndexRemove",
    ] {
        let req = json!({
            "action": forbidden,
            "clientSource": "external_mcp"
        })
        .to_string();
        let resp = dispatch_pipe_request(&state, &req, &auth);
        assert_eq!(
            resp.get("success").and_then(Value::as_bool),
            Some(false),
            "external MCP client must be blocked from mutating action {forbidden}"
        );
    }

    // 未知 action 优雅报错
    let unknown = dispatch_pipe_request(&state, r#"{"action":"nonExistentAction"}"#, &auth);
    assert_eq!(unknown.get("success").and_then(Value::as_bool), Some(false));
}

#[test]
fn local_named_pipe_end_to_end_full_25_action_workflow() {
    let tmp = TempDirGuard::new("pipe_loopback");
    let workspace_dir = tmp.path().join("indexed_root");
    let ssh_dir = workspace_dir.join(".ssh");
    fs::create_dir_all(&ssh_dir).expect("create workspace + .ssh");

    let alpha_path = workspace_dir.join("alpha_report.txt");
    let beta_path = workspace_dir.join("beta_engine.rs");
    let dup1_path = workspace_dir.join("dup_copy_1.bin");
    let dup2_path = workspace_dir.join("dup_copy_2.bin");
    let secret_key_path = ssh_dir.join("id_rsa");

    fs::write(
        &alpha_path,
        "Quarterly summary\nTools3000PureRustMagicPhrase verified on line two\n",
    )
    .expect("write alpha");
    fs::write(&beta_path, "pub fn rust_search_engine() -> bool { true }\n").expect("write beta");
    fs::write(&dup1_path, vec![0xABu8; 4096]).expect("write dup1");
    fs::write(&dup2_path, vec![0xCDu8; 4096]).expect("write dup2");
    fs::write(&secret_key_path, "PRIVATE KEY MATERIAL").expect("write secret");

    let state = Arc::new(ServiceRuntimeState::new_ready_for_test(
        tmp.path().to_path_buf(),
    ));
    let token = unique_test_token();
    let pipe_name = make_token_pipe_name(&token).expect("token pipe name");
    let current_sid = query_current_process_user_sid();

    let server = NamedPipeServerHandle::start(
        Arc::clone(&state),
        PipeListenerConfig {
            pipe_name: pipe_name.clone(),
            expected_client_sid: current_sid,
            use_kernel_service_sddl: false,
            worker_count: 2,
        },
    )
    .expect("start loopback named pipe server");

    // 给予管道工作线程短暂就绪时间（最多重试等待 CreateNamedPipeW 挂起）
    let mut ready_resp = None;
    for _ in 0..30 {
        if let Ok(r) = exchange_pipe_json(&pipe_name, &json!({ "action": "getDbStats" })) {
            ready_resp = Some(r);
            break;
        }
        std::thread::sleep(Duration::from_millis(20));
    }
    let stats_resp = ready_resp.expect("pipe server must accept getDbStats");
    assert_eq!(stats_resp.get("success").and_then(Value::as_bool), Some(true));

    // 1. 内存策略查询、修改与显式修剪
    let mem_set = exchange_pipe_json(
        &pipe_name,
        &json!({
            "action": "updateMemoryPolicy",
            "memoryMode": "full_resident",
            "idleTrimMinutes": 5,
            "idleStopMinutes": 45
        }),
    )
    .expect("updateMemoryPolicy");
    assert_eq!(mem_set.get("success").and_then(Value::as_bool), Some(true));

    let mem_get = exchange_pipe_json(&pipe_name, &json!({ "action": "getMemoryStats" }))
        .expect("getMemoryStats");
    assert_eq!(
        mem_get.get("memoryMode").and_then(Value::as_str),
        Some("full_resident")
    );

    let trim_resp = exchange_pipe_json(&pipe_name, &json!({ "action": "trimMemory" }))
        .expect("trimMemory");
    assert_eq!(trim_resp.get("success").and_then(Value::as_bool), Some(true));

    let gen_resp = exchange_pipe_json(
        &pipe_name,
        &json!({ "action": "getIndexGeneration", "clientSource": "external_cli" }),
    )
    .expect("getIndexGeneration");
    assert_eq!(gen_resp.get("success").and_then(Value::as_bool), Some(true));

    // 2. 排除盘符设置与回查
    let ex_set = exchange_pipe_json(
        &pipe_name,
        &json!({ "action": "updateIndexExcludeDrives", "excludeDrives": ["Z"] }),
    )
    .expect("updateIndexExcludeDrives");
    assert_eq!(ex_set.get("success").and_then(Value::as_bool), Some(true));
    assert!(
        ex_set
            .get("excludedDrives")
            .and_then(Value::as_array)
            .is_some_and(|arr| arr.iter().any(|v| v.as_str() == Some("Z")))
    );

    // 3. 7 条外部文件夹增量加载协议（Begin -> Chunk -> Commit -> Delta -> SetState -> Status）
    let root_str = workspace_dir.to_string_lossy().into_owned();
    let begin = exchange_pipe_json(
        &pipe_name,
        &json!({
            "action": "folderIndexBegin",
            "rootPath": root_str,
            "totalExpectedRecords": 6
        }),
    )
    .expect("folderIndexBegin");
    assert_eq!(begin.get("success").and_then(Value::as_bool), Some(true));
    let vol_key = begin
        .get("volumeKey")
        .and_then(Value::as_str)
        .expect("folder volumeKey")
        .to_string();
    let sync_token = begin
        .get("syncToken")
        .and_then(Value::as_u64)
        .expect("folder syncToken");

    let chunk = exchange_pipe_json(
        &pipe_name,
        &json!({
            "action": "folderIndexChunk",
            "volumeKey": vol_key,
            "syncToken": sync_token,
            "records": [
                [2, 0, ".ssh", true, 16, 0, 0, 0],
                [10, 0, "alpha_report.txt", false, 32, 70, 0, 0],
                [11, 0, "beta_engine.rs", false, 32, 48, 0, 0],
                [12, 0, "dup_copy_1.bin", false, 32, 4096, 0, 0],
                [13, 0, "dup_copy_2.bin", false, 32, 4096, 0, 0],
                [14, 2, "id_rsa", false, 32, 20, 0, 0]
            ]
        }),
    )
    .expect("folderIndexChunk");
    assert_eq!(chunk.get("success").and_then(Value::as_bool), Some(true));
    assert_eq!(chunk.get("added").and_then(Value::as_u64), Some(6));

    let commit = exchange_pipe_json(
        &pipe_name,
        &json!({
            "action": "folderIndexCommit",
            "volumeKey": vol_key,
            "syncToken": sync_token,
            "online": true
        }),
    )
    .expect("folderIndexCommit");
    assert_eq!(commit.get("success").and_then(Value::as_bool), Some(true));
    assert_eq!(commit.get("fileCount").and_then(Value::as_u64), Some(6));

    let delta = exchange_pipe_json(
        &pipe_name,
        &json!({
            "action": "folderIndexDelta",
            "volumeKey": vol_key,
            "upserts": [
                { "id": 15, "parentId": 0, "name": "delta_note.md", "isDir": false, "attrs": 32, "size": 128 }
            ],
            "deletes": []
        }),
    )
    .expect("folderIndexDelta");
    assert_eq!(delta.get("success").and_then(Value::as_bool), Some(true));

    let set_state = exchange_pipe_json(
        &pipe_name,
        &json!({
            "action": "folderIndexSetState",
            "volumeKey": vol_key,
            "online": true,
            "phase": "ready"
        }),
    )
    .expect("folderIndexSetState");
    assert_eq!(set_state.get("success").and_then(Value::as_bool), Some(true));

    let f_status = exchange_pipe_json(&pipe_name, &json!({ "action": "folderIndexStatus" }))
        .expect("folderIndexStatus");
    assert_eq!(f_status.get("success").and_then(Value::as_bool), Some(true));
    assert_eq!(
        f_status
            .get("folders")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(1)
    );

    // 4. 默认名称搜索、内容搜索（真实磁盘读入 + Rust SIMD）、外部 CLI 剥离敏感凭证
    let name_search = exchange_pipe_json(
        &pipe_name,
        &json!({ "query": "ext:rs beta", "searchMode": "name", "limit": 20 }),
    )
    .expect("name search");
    let name_results = name_search
        .get("results")
        .and_then(Value::as_array)
        .expect("results array");
    assert_eq!(name_results.len(), 1);
    assert_eq!(
        name_results[0].get("name").and_then(Value::as_str),
        Some("beta_engine.rs")
    );

    let content_search = exchange_pipe_json(
        &pipe_name,
        &json!({
            "query": "Tools3000PureRustMagicPhrase",
            "searchMode": "content",
            "limit": 20
        }),
    )
    .expect("content search");
    let content_results = content_search
        .get("results")
        .and_then(Value::as_array)
        .expect("content results");
    assert_eq!(content_results.len(), 1);
    assert_eq!(
        content_results[0].get("name").and_then(Value::as_str),
        Some("alpha_report.txt")
    );
    assert_eq!(
        content_results[0]["snippets"][0]["lineNumber"].as_u64(),
        Some(2)
    );

    // 外部 CLI 搜索 `id_rsa` 必须被纵深防线自动剥离
    let ext_search = exchange_pipe_json(
        &pipe_name,
        &json!({
            "query": "id_rsa",
            "searchMode": "name",
            "clientSource": "external_cli"
        }),
    )
    .expect("external cli search");
    assert_eq!(
        ext_search
            .get("results")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(0)
    );

    // 同大小重复文件搜索（sizedupe:）
    let dupe_search = exchange_pipe_json(
        &pipe_name,
        &json!({ "query": "sizedupe: ext:bin", "searchMode": "name" }),
    )
    .expect("sizedupe search");
    assert_eq!(
        dupe_search
            .get("results")
            .and_then(Value::as_array)
            .map(Vec::len),
        Some(2)
    );

    // 5. 虚拟视口三件套（排序模式 + direct_chunked 零拷贝模式 -> fetchViewportPage -> closeViewport）
    let vp_direct = exchange_pipe_json(
        &pipe_name,
        &json!({
            "action": "openViewport",
            "query": "",
            "sortField": "relevance",
            "sortDirection": "asc",
            "pageSize": 16
        }),
    )
    .expect("openViewport direct_chunked");
    assert_eq!(
        vp_direct.get("sessionMode").and_then(Value::as_str),
        Some("direct_chunked")
    );
    let direct_sid = vp_direct
        .get("sessionId")
        .and_then(Value::as_u64)
        .expect("direct_chunked sessionId");
    let _ = exchange_pipe_json(
        &pipe_name,
        &json!({ "action": "closeViewport", "sessionId": direct_sid }),
    )
    .expect("close direct viewport");

    let vp_open = exchange_pipe_json(
        &pipe_name,
        &json!({
            "action": "openViewport",
            "query": "",
            "sortField": "name",
            "sortDirection": "asc",
            "pageSize": 16
        }),
    )
    .expect("openViewport");
    assert_eq!(vp_open.get("success").and_then(Value::as_bool), Some(true));
    let vp_sid = vp_open
        .get("sessionId")
        .and_then(Value::as_u64)
        .expect("viewport sessionId");
    assert!(vp_open.get("totalMatched").and_then(Value::as_u64).unwrap_or(0) >= 6);

    let vp_page = exchange_pipe_json(
        &pipe_name,
        &json!({
            "action": "fetchViewportPage",
            "sessionId": vp_sid,
            "offset": 2,
            "limit": 3
        }),
    )
    .expect("fetchViewportPage");
    assert_eq!(vp_page.get("success").and_then(Value::as_bool), Some(true));
    assert_eq!(vp_page.get("stale").and_then(Value::as_bool), Some(false));
    assert_eq!(
        vp_page.get("results").and_then(Value::as_array).map(Vec::len),
        Some(3)
    );

    let vp_close = exchange_pipe_json(
        &pipe_name,
        &json!({ "action": "closeViewport", "sessionId": vp_sid }),
    )
    .expect("closeViewport");
    assert_eq!(vp_close.get("success").and_then(Value::as_bool), Some(true));

    // 6. 历史记录 5 条（含 query/search 兼容字段）与 cancel
    let rec_run = exchange_pipe_json(
        &pipe_name,
        &json!({ "action": "recordRun", "path": alpha_path.to_string_lossy() }),
    )
    .expect("recordRun");
    assert_eq!(rec_run.get("success").and_then(Value::as_bool), Some(true));

    let rec_s1 = exchange_pipe_json(
        &pipe_name,
        &json!({ "action": "recordSearch", "query": "first_kw" }),
    )
    .expect("recordSearch query");
    assert_eq!(rec_s1.get("success").and_then(Value::as_bool), Some(true));
    let rec_s2 = exchange_pipe_json(
        &pipe_name,
        &json!({ "action": "recordSearch", "search": "second_kw" }),
    )
    .expect("recordSearch compat search");
    assert_eq!(rec_s2.get("success").and_then(Value::as_bool), Some(true));

    let get_h = exchange_pipe_json(
        &pipe_name,
        &json!({ "action": "getSearchHistory", "limit": 20 }),
    )
    .expect("getSearchHistory");
    assert_eq!(
        get_h.get("history").and_then(Value::as_array).map(Vec::len),
        Some(2)
    );

    let del_h = exchange_pipe_json(
        &pipe_name,
        &json!({ "action": "removeSearchHistory", "query": "first_kw" }),
    )
    .expect("removeSearchHistory");
    assert_eq!(del_h.get("success").and_then(Value::as_bool), Some(true));

    let clr_h = exchange_pipe_json(&pipe_name, &json!({ "action": "clearSearchHistory" }))
        .expect("clearSearchHistory");
    assert_eq!(clr_h.get("success").and_then(Value::as_bool), Some(true));

    let cancel = exchange_pipe_json(&pipe_name, &json!({ "action": "cancel" })).expect("cancel");
    assert_eq!(cancel.get("cancelled").and_then(Value::as_bool), Some(true));

    // 7. 外部 MCP 尝试关闭服务必被拦截；文件夹移除与内部 shutdown 优雅停服
    let blocked_shutdown = exchange_pipe_json(
        &pipe_name,
        &json!({ "action": "shutdown", "clientSource": "external_mcp" }),
    )
    .expect("blocked external shutdown");
    assert_eq!(
        blocked_shutdown.get("success").and_then(Value::as_bool),
        Some(false)
    );

    let rm_folder = exchange_pipe_json(
        &pipe_name,
        &json!({ "action": "folderIndexRemove", "rootPath": root_str }),
    )
    .expect("folderIndexRemove");
    assert_eq!(rm_folder.get("success").and_then(Value::as_bool), Some(true));

    let ok_shutdown = exchange_pipe_json(&pipe_name, &json!({ "action": "shutdown" }))
        .expect("internal shutdown");
    assert_eq!(
        ok_shutdown.get("stopping").and_then(Value::as_bool),
        Some(true)
    );

    server.shutdown_and_join();
}

#[test]
fn system_boundary_blocks_non_admin_privileged_writes_and_filters_cross_user_paths() {
    use t3k_service::index::mft_usn::VolumeIndex;
    use t3k_service::index::store::FileRecordInit;
    use t3k_service::index::volume_mount::VolumeDescriptor;

    let tmp = TempDirGuard::new("sys_boundary");
    let state = Arc::new(ServiceRuntimeState::new_ready_for_test(
        tmp.path().to_path_buf(),
    ));

    // 挂载 C:\ 模拟卷，构造 Alice、Bob 与 Public 三个用户目录文件
    let vol = Arc::new(VolumeIndex::new_local(VolumeDescriptor {
        volume_key: "C".to_string(),
        drive_letter: Some('C'),
        host_drive_letter: Some('C'),
        mount_root: r"C:\".to_string(),
        drive_type: 3,
        ..Default::default()
    }));
    vol.with_store_write(|s| {
        s.upsert(
            &FileRecordInit {
                frn: 10,
                parent_frn: 5,
                file_name: "Users".to_string(),
                is_directory: true,
                file_attributes: 0x10,
                ..Default::default()
            },
            true,
            false,
        );
        for (frn, name) in [(11u64, "Alice"), (12u64, "Bob"), (13u64, "Public")] {
            s.upsert(
                &FileRecordInit {
                    frn,
                    parent_frn: 10,
                    file_name: name.to_string(),
                    is_directory: true,
                    file_attributes: 0x10,
                    ..Default::default()
                },
                true,
                false,
            );
        }
        s.upsert(
            &FileRecordInit {
                frn: 101,
                parent_frn: 11,
                file_name: "tenant_doc_alice.txt".to_string(),
                is_directory: false,
                file_attributes: 0x20,
                file_size: 128,
                ..Default::default()
            },
            true,
            false,
        );
        s.upsert(
            &FileRecordInit {
                frn: 102,
                parent_frn: 12,
                file_name: "tenant_doc_bob.txt".to_string(),
                is_directory: false,
                file_attributes: 0x20,
                file_size: 256,
                ..Default::default()
            },
            true,
            false,
        );
        s.upsert(
            &FileRecordInit {
                frn: 103,
                parent_frn: 13,
                file_name: "tenant_doc_public.txt".to_string(),
                is_directory: false,
                file_attributes: 0x20,
                file_size: 64,
                ..Default::default()
            },
            true,
            false,
        );
    });
    vol.set_ready_for_query(true);
    state.add_volume(vol);

    let alice = PipeClientAuthSession::synthetic_for_test(
        "S-1-5-21-1000-2000-3000-1001",
        false,
        r"C:\Users\",
        r"C:\Users\Alice\",
    )
    .with_system_service_boundary_for_test(true);

    // 1. 非管理员客户端在 SYSTEM 边界下调用特权写操作必须被拒绝（即便不传 clientSource）
    for action in [
        "shutdown",
        "rebuild",
        "reindex",
        "updateIndexExcludeDrives",
        "updateMemoryPolicy",
        "trimMemory",
        "saveSnapshot",
        "syncVolumes",
    ] {
        let resp = dispatch_pipe_request(
            &state,
            &json!({ "action": action }).to_string(),
            &alice,
        );
        assert_eq!(
            resp.get("success").and_then(Value::as_bool),
            Some(false),
            "SYSTEM boundary must block {action} for non-admin without clientSource, got: {resp}"
        );
        assert!(state.is_running.load(Ordering::Acquire));
    }

    // 2. 非管理员搜索与视口浏览必须过滤 Bob 的私密路径
    let search_resp = dispatch_pipe_request(
        &state,
        r#"{"action":"search","query":"tenant_doc_","searchMode":"name","limit":20}"#,
        &alice,
    );
    let search_names: Vec<&str> = search_resp["results"]
        .as_array()
        .expect("results array")
        .iter()
        .filter_map(|v| v.get("name").and_then(Value::as_str))
        .collect();
    assert!(search_names.contains(&"tenant_doc_alice.txt"));
    assert!(search_names.contains(&"tenant_doc_public.txt"));
    assert!(!search_names.contains(&"tenant_doc_bob.txt"));

    let vp_resp = dispatch_pipe_request(
        &state,
        r#"{"action":"openViewport","query":"tenant_doc_","pageSize":20}"#,
        &alice,
    );
    assert_eq!(vp_resp.get("success").and_then(Value::as_bool), Some(true));
    let vp_names: Vec<&str> = vp_resp["results"]
        .as_array()
        .expect("vp results")
        .iter()
        .filter_map(|v| v.get("name").and_then(Value::as_str))
        .collect();
    assert!(vp_names.contains(&"tenant_doc_alice.txt"));
    assert!(vp_names.contains(&"tenant_doc_public.txt"));
    assert!(!vp_names.contains(&"tenant_doc_bob.txt"));

    // 3. 管理员与 S-1-5-18 在 SYSTEM 边界下可访问全盘并执行管理控制写操作
    let admin = PipeClientAuthSession::synthetic_for_test(
        "S-1-5-21-1000-2000-3000-500",
        true,
        r"C:\Users\",
        r"C:\Users\Admin\",
    )
    .with_system_service_boundary_for_test(true);
    let admin_search = dispatch_pipe_request(
        &state,
        r#"{"action":"search","query":"tenant_doc_bob","searchMode":"name"}"#,
        &admin,
    );
    assert_eq!(
        admin_search["results"].as_array().map(Vec::len),
        Some(1)
    );
    let admin_exclude = dispatch_pipe_request(
        &state,
        r#"{"action":"updateIndexExcludeDrives","excludeDrives":["Z"]}"#,
        &admin,
    );
    assert_eq!(
        admin_exclude.get("success").and_then(Value::as_bool),
        Some(true)
    );

    // 4. 非 SYSTEM 便携模式下保持同用户非提权客户端向后兼容
    let portable_user = PipeClientAuthSession::synthetic_for_test(
        "S-1-5-21-1000-2000-3000-1001",
        false,
        r"C:\Users\",
        r"C:\Users\Alice\",
    )
    .with_system_service_boundary_for_test(false);
    let portable_mem = dispatch_pipe_request(
        &state,
        r#"{"action":"updateMemoryPolicy","memoryMode":"idle_trim"}"#,
        &portable_user,
    );
    assert_eq!(
        portable_mem.get("success").and_then(Value::as_bool),
        Some(true)
    );
    let portable_shutdown =
        dispatch_pipe_request(&state, r#"{"action":"shutdown"}"#, &portable_user);
    assert_eq!(
        portable_shutdown.get("success").and_then(Value::as_bool),
        Some(true)
    );
}

#[test]
fn folder_index_multi_tenant_client_sid_isolation_e2e() {
    let tmp = TempDirGuard::new("folder_tenant");
    let root_str = r"D:\TenantShare\SharedVault".to_string();

    let state = Arc::new(ServiceRuntimeState::new_ready_for_test(
        tmp.path().to_path_buf(),
    ));

    let alice = PipeClientAuthSession::synthetic_for_test(
        "S-1-5-21-1000-2000-3000-1001",
        false,
        r"C:\Users\",
        r"C:\Users\Alice\",
    )
    .with_system_service_boundary_for_test(true);
    let bob = PipeClientAuthSession::synthetic_for_test(
        "S-1-5-21-1000-2000-3000-1002",
        false,
        r"C:\Users\",
        r"C:\Users\Bob\",
    )
    .with_system_service_boundary_for_test(true);

    // Alice 发起暂存
    let begin_a = dispatch_pipe_request(
        &state,
        &json!({
            "action": "folderIndexBegin",
            "rootPath": root_str,
            "syncToken": 777
        })
        .to_string(),
        &alice,
    );
    assert_eq!(begin_a.get("success").and_then(Value::as_bool), Some(true));
    let vol_key = begin_a["volumeKey"].as_str().unwrap().to_string();

    // Bob 无法劫持 Alice 的 staging session
    let bob_chunk = dispatch_pipe_request(
        &state,
        &json!({
            "action": "folderIndexChunk",
            "volumeKey": vol_key,
            "syncToken": 777,
            "records": [[99, 0, "bob_injected.txt", false, 32, 10, 0, 0]]
        })
        .to_string(),
        &bob,
    );
    assert_eq!(bob_chunk.get("success").and_then(Value::as_bool), Some(false));

    // Alice 完成分块与提交
    let chunk_a = dispatch_pipe_request(
        &state,
        &json!({
            "action": "folderIndexChunk",
            "volumeKey": vol_key,
            "syncToken": 777,
            "records": [[10, 0, "alice_vault_note.txt", false, 32, 120, 0, 0]]
        })
        .to_string(),
        &alice,
    );
    assert_eq!(chunk_a.get("success").and_then(Value::as_bool), Some(true));
    let commit_a = dispatch_pipe_request(
        &state,
        &json!({
            "action": "folderIndexCommit",
            "volumeKey": vol_key,
            "syncToken": 777,
            "online": true
        })
        .to_string(),
        &alice,
    );
    assert_eq!(commit_a.get("success").and_then(Value::as_bool), Some(true));

    // Bob 既无法在 folderIndexStatus/search/openViewport/getIndexGeneration 看见 Alice 数据，也无法修改/删除
    let status_b = dispatch_pipe_request(&state, r#"{"action":"folderIndexStatus"}"#, &bob);
    assert_eq!(status_b["folders"].as_array().map(Vec::len), Some(0));

    let delta_b = dispatch_pipe_request(
        &state,
        &json!({
            "action": "folderIndexDelta",
            "volumeKey": vol_key,
            "deletes": [10]
        })
        .to_string(),
        &bob,
    );
    assert_eq!(delta_b.get("success").and_then(Value::as_bool), Some(false));

    let set_state_b = dispatch_pipe_request(
        &state,
        &json!({
            "action": "folderIndexSetState",
            "volumeKey": vol_key,
            "online": false
        })
        .to_string(),
        &bob,
    );
    assert_eq!(set_state_b.get("success").and_then(Value::as_bool), Some(false));

    let remove_b = dispatch_pipe_request(
        &state,
        &json!({ "action": "folderIndexRemove", "volumeKey": vol_key }).to_string(),
        &bob,
    );
    assert_eq!(remove_b.get("removed").and_then(Value::as_u64), Some(0));

    let search_b = dispatch_pipe_request(
        &state,
        r#"{"action":"search","query":"alice_vault_note","searchMode":"name"}"#,
        &bob,
    );
    assert_eq!(search_b["results"].as_array().map(Vec::len), Some(0));

    let gen_b = dispatch_pipe_request(&state, r#"{"action":"getIndexGeneration"}"#, &bob);
    assert_eq!(gen_b.get("totalIndexedFiles").and_then(Value::as_u64), Some(0));

    let search_a = dispatch_pipe_request(
        &state,
        r#"{"action":"search","query":"alice_vault_note","searchMode":"name"}"#,
        &alice,
    );
    assert_eq!(search_a["results"].as_array().map(Vec::len), Some(1));

    // Bob 挂载相同物理目录后互相完全独立，Bob 删除仅移除自己的卷
    let begin_b = dispatch_pipe_request(
        &state,
        &json!({
            "action": "folderIndexBegin",
            "rootPath": root_str,
            "syncToken": 888
        })
        .to_string(),
        &bob,
    );
    assert_eq!(begin_b.get("success").and_then(Value::as_bool), Some(true));
    let _ = dispatch_pipe_request(
        &state,
        &json!({
            "action": "folderIndexChunk",
            "volumeKey": vol_key,
            "syncToken": 888,
            "records": [[20, 0, "bob_vault_note.txt", false, 32, 64, 0, 0]]
        })
        .to_string(),
        &bob,
    );
    let _ = dispatch_pipe_request(
        &state,
        &json!({
            "action": "folderIndexCommit",
            "volumeKey": vol_key,
            "syncToken": 888,
            "online": true
        })
        .to_string(),
        &bob,
    );

    let search_b2 = dispatch_pipe_request(
        &state,
        r#"{"action":"search","query":"vault_note","searchMode":"name"}"#,
        &bob,
    );
    assert_eq!(search_b2["results"].as_array().map(Vec::len), Some(1));
    assert_eq!(
        search_b2["results"][0].get("name").and_then(Value::as_str),
        Some("bob_vault_note.txt")
    );

    let remove_b2 = dispatch_pipe_request(
        &state,
        &json!({ "action": "folderIndexRemove", "volumeKey": vol_key }).to_string(),
        &bob,
    );
    assert_eq!(remove_b2.get("removed").and_then(Value::as_u64), Some(1));

    // Alice 的卷完好无损
    let status_a = dispatch_pipe_request(&state, r#"{"action":"folderIndexStatus"}"#, &alice);
    assert_eq!(status_a["folders"].as_array().map(Vec::len), Some(1));
}
