//! Round 2B 端到端双进程 / 真实命名管道唤醒与防卡死防回退集成测试。
//!
//! 全程在完全隔离的临时目录与一次性 32 位十六进制 `--pipe-token` 下运行，
//! 严禁触碰、探测、停止或影响宿主机生产 `Tools3000_SearchService` 与用户数据。

use std::fs;
use std::path::PathBuf;
use std::process::{Child, Command, Stdio};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{Duration, Instant, SystemTime, UNIX_EPOCH};

use serde_json::{Value, json};
use t3k_search::{
    ExternalFolderRecord, IndexedFolderConfig, SearchFeatureModule,
    build_folder_index_begin_payload, build_folder_index_chunk_payloads,
    build_folder_index_commit_payload, clear_global_demand_start_hook,
    make_external_folder_volume_key, set_global_demand_start_hook,
};
use t3k_service::index::mft_usn::VolumeIndex;
use t3k_service::index::store::FileRecordInit;
use t3k_service::index::volume_mount::VolumeDescriptor;
use t3k_service::ipc::auth::query_current_process_user_sid;
use t3k_service::ipc::dispatch::ServiceRuntimeState;
use t3k_service::ipc::protocol::make_token_pipe_name;
use t3k_service::ipc::server::{NamedPipeServerHandle, PipeListenerConfig};
use t3k_service::lifecycle::scm::ScmStatusController;

struct ChildKillGuard(Option<Child>);

impl Drop for ChildKillGuard {
    fn drop(&mut self) {
        if let Some(mut child) = self.0.take() {
            let _ = child.kill();
            let _ = child.wait();
        }
    }
}

fn unique_hex_token(case_id: u64) -> String {
    let nanos = SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_nanos())
        .unwrap_or(0);
    let pid = std::process::id() as u128;
    let hi = (nanos ^ (pid << 64) ^ (case_id as u128 * 0x9E37_79B9_7F4A_7C15)) as u64;
    let lo = ((nanos >> 32) ^ (pid * 0xBF58_476D_1CE4_E5B9) ^ (case_id as u128)) as u64;
    format!("{hi:016x}{lo:016x}")
}

fn write_exclude_all_drives_policy(db_dir: &PathBuf) {
    fs::create_dir_all(db_dir).expect("create isolated db dir");
    let drives: Vec<String> = ('A'..='Z').map(|c| c.to_string()).collect();
    let policy = json!({
        "version": 1,
        "excludeDrives": drives,
    });
    fs::write(
        db_dir.join("index_policy.json"),
        serde_json::to_string_pretty(&policy).unwrap(),
    )
    .expect("write isolated index_policy.json");
}

fn spawn_isolated_service_process(
    token: &str,
    sid: &str,
    db_dir: &PathBuf,
    ns_prefix: &str,
) -> Child {
    let exe = env!("CARGO_BIN_EXE_Tools3000_Service");
    Command::new(exe)
        .arg("--portable-isolated")
        .arg(format!("--pipe-token={token}"))
        .arg(format!("--client-sid={sid}"))
        .arg(format!("--db-dir={}", db_dir.display()))
        .env("TOOLS3000_RUNTIME_NS", ns_prefix)
        .env("TOOLS3000_ALLOW_SCM_SERVICE", "0")
        .env("TOOLS3000_DATA_ROOT", db_dir)
        .stdin(Stdio::null())
        .stdout(Stdio::null())
        .stderr(Stdio::null())
        .spawn()
        .expect("spawn isolated Tools3000_Service.exe")
}

#[test]
fn two_process_real_service_cold_wake_search_hot_latency_and_reconnect_e2e() {
    let sid = query_current_process_user_sid().expect("query current user SID");
    let token = unique_hex_token(1);
    let ns = format!("Tools3000WakeE2E_{}", std::process::id());
    let temp_root = std::env::temp_dir().join(format!("t3k_wake_e2e_{}_{}", std::process::id(), &token[..8]));
    let db_dir = temp_root.join("db");
    write_exclude_all_drives_policy(&db_dir);

    clear_global_demand_start_hook();
    let search_mod = SearchFeatureModule::with_pipe_identity(&sid, &token, true);
    let client = search_mod.pipe_client();

    // 1. 冷态 DEMAND_START 守卫：服务未启动时只读探测绝不拉起进程
    assert!(!client.is_service_running_now(20));

    // 2. 启动隔离态真实 Tools3000_Service.exe 子进程（模拟按需唤醒）
    let mut proc_guard = ChildKillGuard(Some(spawn_isolated_service_process(&token, &sid, &db_dir, &ns)));

    // 等待命名管道就绪并完成初始化（应 < 3s，绝不永久 initializing）
    let wake_deadline = Instant::now() + Duration::from_secs(10);
    let mut ready_seen = false;
    while Instant::now() < wake_deadline {
        if let Ok(stats) = client.exchange_json_action(&json!({ "action": "getIndexGeneration" }), false)
            && stats.get("running").and_then(Value::as_bool) == Some(true)
            && stats.get("ready").and_then(Value::as_bool) == Some(true)
        {
            ready_seen = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    assert!(ready_seen, "isolated Tools3000_Service.exe failed to become ready within 10s");

    // 3. 经 SSOT 外部文件夹分块协议写入真实索引，包含用户复现的中文双词用例「建邦 账号密码」及 2000 条干扰项
    let folder_root_path = temp_root.join("docs");
    fs::create_dir_all(&folder_root_path).expect("create isolated docs dir");
    let folder_root = folder_root_path.display().to_string();
    let volume_key = make_external_folder_volume_key(&folder_root).expect("derive volume key");
    let folder_cfg = IndexedFolderConfig {
        id: "e2e_docs".to_string(),
        path: folder_root,
        display_label: "E2E Docs".to_string(),
        remote_unc: String::new(),
        enabled: true,
        is_network_drive: false,
        monitor_changes: false,
        rescan_interval_minutes: 60,
    };

    let mut records = Vec::with_capacity(2004);
    records.push(ExternalFolderRecord {
        id: 10,
        parent_id: 5,
        file_name: "建邦集团".to_string(),
        is_directory: true,
        attributes: 0x10,
        file_size: 0,
        creation_time: 133_500_000_000_000_000,
        last_write_time: 133_500_000_000_000_000,
    });
    records.push(ExternalFolderRecord {
        id: 11,
        parent_id: 5,
        file_name: "建邦_账号密码_2026.xlsx".to_string(),
        is_directory: false,
        attributes: 0x20,
        file_size: 4096,
        creation_time: 133_500_000_000_000_000,
        last_write_time: 133_500_000_000_000_000,
    });
    records.push(ExternalFolderRecord {
        id: 12,
        parent_id: 10,
        file_name: "内部系统账号密码说明.txt".to_string(),
        is_directory: false,
        attributes: 0x20,
        file_size: 1024,
        creation_time: 133_500_000_000_000_000,
        last_write_time: 133_500_000_000_000_000,
    });
    for i in 0..2000u64 {
        records.push(ExternalFolderRecord {
            id: 100 + i,
            parent_id: 5,
            file_name: format!("document_{i:04}.txt"),
            is_directory: false,
            attributes: 0x20,
            file_size: 512 + i,
            creation_time: 133_400_000_000_000_000,
            last_write_time: 133_400_000_000_000_000,
        });
    }

    let begin_payload = build_folder_index_begin_payload(&folder_cfg, &volume_key, 1, records.len());
    let begin_resp = client
        .exchange_json_action(&begin_payload, false)
        .expect("folderIndexBegin");
    assert_eq!(begin_resp["success"], json!(true), "begin={begin_resp}");

    for chunk_payload in build_folder_index_chunk_payloads(&volume_key, 1, &records) {
        let chunk_resp = client
            .exchange_json_action(&chunk_payload, false)
            .expect("folderIndexChunk");
        assert_eq!(chunk_resp["success"], json!(true), "chunk={chunk_resp}");
    }

    let commit_payload = build_folder_index_commit_payload(&volume_key, 1, true, 1798594000);
    let commit_resp = client
        .exchange_json_action(&commit_payload, false)
        .expect("folderIndexCommit");
    assert_eq!(commit_resp["success"], json!(true), "commit={commit_resp}");

    // 4. 首次搜索 + 二次热搜（复用 OVERLAPPED keep-alive 连接池），断言 0 initializing、准确命中且热搜 < 50ms
    let first_vp = client
        .exchange_json_action(
            &json!({
                "action": "openViewport",
                "query": "建邦 账号密码",
                "queryId": 1,
                "pageSize": 64,
                "matchPath": true,
            }),
            false,
        )
        .expect("first openViewport");
    assert_eq!(first_vp["success"], json!(true));
    assert_ne!(first_vp.get("initializing").and_then(Value::as_bool), Some(true));
    assert_eq!(first_vp["totalMatched"], json!(2));

    let t_hot = Instant::now();
    let second_vp = client
        .exchange_json_action(
            &json!({
                "action": "openViewport",
                "query": "建邦 账号密码",
                "queryId": 2,
                "pageSize": 64,
                "matchPath": true,
            }),
            false,
        )
        .expect("second hot openViewport");
    let hot_ms = t_hot.elapsed().as_millis();
    assert_eq!(second_vp["success"], json!(true));
    assert_eq!(second_vp["totalMatched"], json!(2));
    assert!(
        hot_ms < 50,
        "hot keep-alive pipe search must complete in < 50ms, got {hot_ms}ms"
    );

    // 5. 模拟连续击键防抖 + 取消抢占：连续输入递增词元，目录+文件精准收敛且 0 挂死
    for (idx, (partial, expected_hits)) in [
        ("建", 3usize),
        ("建邦", 3usize),
        ("建邦 账", 2usize),
        ("建邦 账号", 2usize),
        ("建邦 账号密码", 2usize),
    ]
    .iter()
    .enumerate()
    {
        if idx > 0 {
            let cancel_resp = client
                .exchange_json_action(&json!({ "action": "cancel" }), false)
                .expect("cancel fast lane");
            assert_eq!(cancel_resp["success"], json!(true));
        }
        let step_resp = client
            .exchange_json_action(
                &json!({
                    "action": "openViewport",
                    "query": partial,
                    "queryId": (10 + idx) as u64,
                    "pageSize": 32,
                    "matchPath": true,
                }),
                false,
            )
            .expect("keystroke burst openViewport");
        assert_eq!(step_resp["success"], json!(true));
        assert_eq!(step_resp["totalMatched"], json!(*expected_hits));
    }

    // 6. 模拟服务端重启断连重连：优雅关闭第一个进程 -> 拉起第二个进程 -> 复用同令牌客户端必须透明重连成功！
    let shutdown_resp = client
        .exchange_json_action(&json!({ "action": "shutdown", "saveSnapshot": false }), false)
        .expect("graceful shutdown");
    assert_eq!(shutdown_resp["success"], json!(true));
    if let Some(mut child) = proc_guard.0.take() {
        let wait_deadline = Instant::now() + Duration::from_secs(5);
        while Instant::now() < wait_deadline {
            if child.try_wait().ok().flatten().is_some() {
                break;
            }
            std::thread::sleep(Duration::from_millis(30));
        }
        let _ = child.kill();
        let _ = child.wait();
    }

    // 确认服务停机后不会卡死
    let _ = client.exchange_json_action(&json!({ "action": "getIndexGeneration" }), false);

    // 重新拉起第二个真实隔离服务实例，验证连接池自动丢弃旧死句柄并透明重建连接
    proc_guard.0 = Some(spawn_isolated_service_process(&token, &sid, &db_dir, &ns));
    let mut reconnected = false;
    let reconn_deadline = Instant::now() + Duration::from_secs(10);
    while Instant::now() < reconn_deadline {
        if let Ok(resp) = client.exchange_json_action(&json!({ "action": "getDbStats" }), false)
            && resp.get("success").and_then(Value::as_bool) == Some(true)
        {
            reconnected = true;
            break;
        }
        std::thread::sleep(Duration::from_millis(40));
    }
    assert!(
        reconnected,
        "client pooled pipe must transparently reconnect after service restart"
    );

    // 优雅清理第二个子进程与临时目录
    let _ = client.exchange_json_action(&json!({ "action": "shutdown", "saveSnapshot": false }), false);
    drop(proc_guard);
    let _ = fs::remove_dir_all(&temp_root);
}

#[test]
fn in_process_named_pipe_cold_initializing_to_ready_transition_and_50k_hot_query() {
    let sid = query_current_process_user_sid().expect("query current user SID");
    let token = unique_hex_token(2);
    let pipe_name = make_token_pipe_name(&token).expect("valid token pipe");
    let temp_root = std::env::temp_dir().join(format!("t3k_pipe_trans_{}_{}", std::process::id(), &token[..8]));
    fs::create_dir_all(&temp_root).expect("create temp root");

    let scm = Arc::new(ScmStatusController::new());
    let state = Arc::new(ServiceRuntimeState::new(Some(temp_root.join("Tools3000.db")), scm));
    // 故意先处于冷启未就绪态（parsers_assembled=false）
    state.parsers_assembled.store(false, Ordering::Release);
    state.search_index_ready.store(false, Ordering::Release);

    let server = NamedPipeServerHandle::start(
        Arc::clone(&state),
        PipeListenerConfig {
            pipe_name: pipe_name.clone(),
            expected_client_sid: Some(sid.clone()),
            use_kernel_service_sddl: false,
            worker_count: 6,
        },
    )
    .expect("start named pipe server");

    let search_mod = SearchFeatureModule::with_pipe_identity(&sid, &token, true);
    let client = search_mod.pipe_client();

    // 等待监听上线
    for _ in 0..30 {
        if client.is_service_running_now(20) {
            break;
        }
        std::thread::sleep(Duration::from_millis(10));
    }
    assert!(client.is_service_running_now(40));

    // 阶段 1：索引尚未装配 -> openViewport 必须诚实返回 initializing=true，而 getDbStats 允许通行
    let cold_vp = client
        .exchange_json_action(
            &json!({ "action": "openViewport", "query": "建邦 账号密码", "queryId": 1 }),
            false,
        )
        .expect("cold openViewport");
    assert_eq!(cold_vp["initializing"], json!(true));
    let cold_stats = client
        .exchange_json_action(&json!({ "action": "getDbStats" }), false)
        .expect("cold getDbStats");
    assert_eq!(cold_stats["success"], json!(true));
    assert_eq!(cold_stats["indexing"], json!(true));

    // 阶段 2：注入 50,000 条模拟文件并翻转为就绪态
    let vol = Arc::new(VolumeIndex::new_local(VolumeDescriptor {
        volume_key: "Z".to_string(),
        drive_letter: Some('Z'),
        host_drive_letter: Some('Z'),
        mount_root: r"Z:\".to_string(),
        ..Default::default()
    }));
    vol.with_store_write(|s| {
        s.upsert(
            &FileRecordInit {
                frn: 10,
                parent_frn: 5,
                file_name: "建邦项目资料".to_string(),
                is_directory: true,
                file_attributes: 0x10,
                ..Default::default()
            },
            true,
            false,
        );
        s.upsert(
            &FileRecordInit {
                frn: 11,
                parent_frn: 10,
                file_name: "财务系统账号密码表.xlsx".to_string(),
                is_directory: false,
                file_attributes: 0x20,
                file_size: 16384,
                ..Default::default()
            },
            true,
            false,
        );
        for i in 0..50_000u64 {
            s.upsert(
                &FileRecordInit {
                    frn: 100 + i,
                    parent_frn: 5,
                    file_name: format!("project_asset_{i:05}.dat"),
                    is_directory: false,
                    file_attributes: 0x20,
                    file_size: 1024 + i,
                    ..Default::default()
                },
                true,
                false,
            );
        }
    });
    vol.set_ready_for_query(true);
    state.add_volume(vol);
    state.parsers_assembled.store(true, Ordering::Release);
    state.search_index_ready.store(true, Ordering::Release);

    // 阶段 3：立刻从 initializing 跃迁为 ready，且两遍路径匹配 + 热搜 < 50ms！
    let warm_vp = client
        .exchange_json_action(
            &json!({
                "action": "openViewport",
                "query": "建邦 账号密码",
                "queryId": 2,
                "matchPath": true,
                "pageSize": 64
            }),
            false,
        )
        .expect("warm openViewport");
    assert_eq!(warm_vp["success"], json!(true));
    assert_ne!(warm_vp.get("initializing").and_then(Value::as_bool), Some(true));
    assert_eq!(warm_vp["totalMatched"], json!(1));
    assert_eq!(
        warm_vp["results"][0]["name"],
        json!("财务系统账号密码表.xlsx")
    );

    let t_hot = Instant::now();
    let hot_vp = client
        .exchange_json_action(
            &json!({
                "action": "openViewport",
                "query": "建邦 账号密码",
                "queryId": 3,
                "matchPath": true,
                "pageSize": 64
            }),
            false,
        )
        .expect("hot openViewport");
    let hot_ms = t_hot.elapsed().as_millis();
    assert_eq!(hot_vp["totalMatched"], json!(1));
    assert!(
        hot_ms < 50,
        "50k indexed hot query over real OVERLAPPED keep-alive pipe took {hot_ms}ms (>= 50ms)"
    );

    // 清理：确保测试结束时全局钩子干干净净
    let wake_flag = Arc::new(AtomicBool::new(false));
    let wf = Arc::clone(&wake_flag);
    set_global_demand_start_hook(Arc::new(move || {
        wf.store(true, Ordering::Release);
        false
    }));
    // 服务已在线时绝不应再次调用 demand_start_hook
    let gen_resp = client
        .exchange_json_action(&json!({ "action": "getIndexGeneration" }), true)
        .expect("getIndexGeneration");
    assert_eq!(gen_resp["ready"], json!(true));
    assert!(!wake_flag.load(Ordering::Acquire));
    clear_global_demand_start_hook();

    server.shutdown_and_join();
    let _ = fs::remove_dir_all(&temp_root);
}
