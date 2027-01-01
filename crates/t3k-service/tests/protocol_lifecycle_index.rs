//! 协议分帧、CLI/端点裁决、SCM/内存策略与索引存储（EASYDB03 / EASYDL01 / SensitivePathGuard）防回退测试。

use std::fs;
use std::path::{Path, PathBuf};
use std::sync::Arc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::time::{SystemTime, UNIX_EPOCH};

use t3k_isolation::RuntimeNamespace;
use t3k_service::cli::{
    is_ifilter_worker_invocation, parse_cli_args, resolve_endpoint_config,
};
use t3k_service::index::delta_sidecar::{
    DELTA_MAGIC_V1, DELTA_VERSION_V1, DeltaHeaderV1, DeltaVolumeInput, encode_delta_sidecar_bytes,
    parse_delta_sidecar_bytes,
};
use t3k_service::index::sensitive_guard::{
    SENSITIVE_CREDENTIAL_DIR_MARKERS, SENSITIVE_CREDENTIAL_FILE_NAMES,
    is_sensitive_credential_path, should_skip_metadata_handle_touch,
};
use t3k_service::index::snapshot_v3::{
    DB_MAGIC_V3, DB_VERSION_V3, DbHeaderV3, DbVolumeDirectoryV3, STORED_FILE_RECORD_BYTES_V3,
    VolumeSnapshotInput, inspect_snapshot_stats, load_snapshot_v3, parse_snapshot_v3_bytes,
    save_snapshot_v3, should_rebuild_for_usn_journal_id_mismatch,
};
use t3k_service::index::store::{FileIndexStore, FileRecordInit, StoredFileRecord};
use t3k_service::index::volume_mount::{
    format_mount_display_path, is_unc_path, make_external_folder_volume_key, make_volume_key,
    normalize_exclude_volume_token, normalize_folder_root, normalize_mount_root,
    parse_volume_guid_bytes, select_primary_mount_path,
};
use t3k_service::ipc::auth::{
    PipeClientAuthSession, is_action_allowed_for_external, is_external_client_source,
    is_path_allowed_for_client, is_sensitive_credential_path_external,
};
use t3k_service::ipc::protocol::{
    HEADER_SIZE, KERNEL_AUTH_PIPE_NAME, MAX_FRAME_BYTES, MAX_REQUEST_BYTES, decode_frame_header,
    encode_frame_header, is_safe_sid_characters, is_valid_pipe_token,
    make_kernel_service_pipe_sddl, make_token_pipe_name, make_user_pipe_sddl,
    make_user_sid_pipe_name,
};
use t3k_service::lifecycle::memory_policy::{
    CooperativeTrimCheckpointInput, IdleTrimAbortReason, IdleTrimEligibilityInput,
    MAX_CONCURRENT_HEAVY_QUERIES_HDD, MAX_CONCURRENT_HEAVY_QUERIES_SSD, PeriodicPersistenceInput,
    QueryConcurrencyGate, ServiceMemoryMode, ShutdownPersistenceInput, SnapshotPersistenceAction,
    compute_max_concurrent_heavy_queries, decide_periodic_persistence_action,
    decide_shutdown_persistence_action, evaluate_cooperative_trim_yield,
    evaluate_idle_trim_eligibility, should_evict_working_set_to_pagefile,
};
use t3k_service::lifecycle::runtime_support::{
    build_single_instance_mutex_name, resolve_service_db_path_with,
};
use t3k_service::lifecycle::scm::{
    SERVICE_SHUTDOWN_HARD_TIMEOUT_MS, SessionDescriptor, accepted_service_controls,
    count_remaining_interactive_sessions, should_stop_on_service_control,
    should_stop_on_session_change,
};
use windows::Win32::System::RemoteDesktop::{WTSActive, WTSDisconnected, WTSIdle, WTSListen};
use windows::Win32::System::Services::{
    SERVICE_ACCEPT_SESSIONCHANGE, SERVICE_ACCEPT_SHUTDOWN, SERVICE_ACCEPT_STOP,
    SERVICE_CONTROL_INTERROGATE, SERVICE_CONTROL_SHUTDOWN, SERVICE_CONTROL_STOP,
};
use windows::Win32::UI::WindowsAndMessaging::{WTS_SESSION_LOGOFF, WTS_SESSION_LOGON};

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
            "t3k_svc_test_{tag}_{}_{ts}",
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

#[test]
fn frame_header_roundtrip_and_limits() {
    assert_eq!(HEADER_SIZE, 4);
    let hdr = encode_frame_header(4096, MAX_REQUEST_BYTES).expect("encode 4096B");
    assert_eq!(hdr, 4096u32.to_le_bytes());
    assert_eq!(
        decode_frame_header(hdr, MAX_REQUEST_BYTES).expect("decode 4096B"),
        4096
    );

    // 0 字节帧与超限帧必须安全拒载
    assert!(encode_frame_header(0, MAX_REQUEST_BYTES).is_err());
    assert!(decode_frame_header(0u32.to_le_bytes(), MAX_REQUEST_BYTES).is_err());
    assert!(encode_frame_header(MAX_REQUEST_BYTES + 1, MAX_REQUEST_BYTES).is_err());
    assert!(
        decode_frame_header((MAX_REQUEST_BYTES as u32 + 1).to_le_bytes(), MAX_REQUEST_BYTES)
            .is_err()
    );

    let max_resp = encode_frame_header(MAX_FRAME_BYTES, MAX_FRAME_BYTES).expect("64MiB max");
    assert_eq!(
        decode_frame_header(max_resp, MAX_FRAME_BYTES).expect("decode 64MiB"),
        MAX_FRAME_BYTES
    );
    assert!(
        decode_frame_header((MAX_FRAME_BYTES as u32 + 1).to_le_bytes(), MAX_FRAME_BYTES).is_err()
    );
}

#[test]
fn pipe_naming_and_sddl_compat_contract() {
    let token = "0123456789abcdef0123456789abcdef";
    let sid = "S-1-5-21-1000-2000-3000-1001";
    assert!(is_valid_pipe_token(token));
    assert!(!is_valid_pipe_token("short"));
    assert!(!is_valid_pipe_token("zzzzzzzzzzzzzzzzzzzzzzzzzzzzzzzz"));
    assert!(is_safe_sid_characters(sid));
    assert!(!is_safe_sid_characters("S-1-5-21;DROP"));

    assert_eq!(
        make_token_pipe_name(token).as_deref(),
        Some(r"\\.\pipe\Tools3000SearchPipe-0123456789abcdef0123456789abcdef")
    );
    assert_eq!(
        make_user_sid_pipe_name(sid).as_deref(),
        Some(r"\\.\pipe\Tools3000SearchPipe_Sid_S-1-5-21-1000-2000-3000-1001")
    );

    let user_sddl = make_user_pipe_sddl(sid).expect("user SDDL");
    assert!(user_sddl.contains("S:(ML;;NW;;;ME)"));
    assert!(user_sddl.contains(sid));
    assert!(user_sddl.contains("SY"));

    let kernel_sddl = make_kernel_service_pipe_sddl();
    assert!(kernel_sddl.contains("S:(ML;;NW;;;ME)"));
    assert!(kernel_sddl.contains("IU"));
}

#[test]
fn cli_ifilter_priority_localsystem_dbdir_and_portable_isolation() {
    assert!(is_ifilter_worker_invocation([
        "Tools3000_Service.exe",
        "--ifilter-worker"
    ]));
    assert!(!is_ifilter_worker_invocation([
        "Tools3000_Service.exe",
        "--debug"
    ]));

    let prod_ns = RuntimeNamespace::from_lookup(|_| None);
    let sandbox_ns = RuntimeNamespace::from_lookup(|k| {
        if k == "TOOLS3000_RUNTIME_NS" {
            Some("ci_sandbox_01".to_string())
        } else {
            None
        }
    });

    // 1. LocalSystem 必须忽略 --db-dir 并使用 KernelAuth 主管道
    let parsed_sys = parse_cli_args(
        [
            "Tools3000_Service.exe",
            "--db-dir=C:\\EvilDir\\Drop",
            "--client-sid=S-1-5-21-1-2-3-1001",
            "--pipe-token=0123456789abcdef0123456789abcdef",
        ],
        |_| None,
    );
    let ep_sys = resolve_endpoint_config(&parsed_sys, true, None, prod_ns.clone(), false)
        .expect("LocalSystem endpoint");
    assert_eq!(ep_sys.primary_pipe_name, KERNEL_AUTH_PIPE_NAME);
    assert!(ep_sys.use_kernel_service_sddl);
    assert!(ep_sys.custom_db_dir.is_none());

    // 2. --portable-isolated 缺少合法 token 或 client-sid 必须拒绝启动
    let bad_iso_no_sid = parse_cli_args(
        [
            "Tools3000_Service.exe",
            "--portable-isolated",
            "--pipe-token=0123456789abcdef0123456789abcdef",
        ],
        |_| None,
    );
    assert!(
        resolve_endpoint_config(&bad_iso_no_sid, false, None, prod_ns.clone(), false).is_err()
    );

    let bad_iso_no_tok = parse_cli_args(
        [
            "Tools3000_Service.exe",
            "--portable-isolated",
            "--client-sid=S-1-5-21-1-2-3-1001",
        ],
        |_| None,
    );
    assert!(
        resolve_endpoint_config(&bad_iso_no_tok, false, None, prod_ns.clone(), false).is_err()
    );

    // 3. 合法 --portable-isolated 走独立 token 管道与 Local\Tools3000_Service_Instance_<token> 互斥锁
    let good_iso = parse_cli_args(
        [
            "Tools3000_Service.exe",
            "--portable-isolated",
            "--pipe-token=abcdef0123456789abcdef0123456789",
            "--client-sid=S-1-5-21-1-2-3-1001",
            "--db-dir=C:\\Temp\\IsolatedDb",
        ],
        |k| {
            if k == "TOOLS3000_TEST_ONLY_DRIVE" {
                Some("d".to_string())
            } else {
                None
            }
        },
    );
    let ep_iso = resolve_endpoint_config(&good_iso, false, None, prod_ns.clone(), false)
        .expect("valid portable-isolated");
    assert_eq!(
        ep_iso.primary_pipe_name,
        r"\\.\pipe\Tools3000SearchPipe-abcdef0123456789abcdef0123456789"
    );
    assert_eq!(
        ep_iso.isolated_portable_token.as_deref(),
        Some("abcdef0123456789abcdef0123456789")
    );
    assert_eq!(ep_iso.test_only_drive, Some('D'));
    assert_eq!(
        build_single_instance_mutex_name(ep_iso.isolated_portable_token.as_deref(), &prod_ns, true),
        r"Local\Tools3000_Service_Instance_abcdef0123456789abcdef0123456789"
    );

    // 4. 非生产命名空间对常规管道施加沙箱前缀隔离
    let ep_sandbox =
        resolve_endpoint_config(&parsed_sys, true, None, sandbox_ns.clone(), true)
            .expect("sandbox endpoint");
    assert!(ep_sandbox.primary_pipe_name.contains(&sandbox_ns.prefix));

    // 5. LocalSystem 在 resolve_service_db_path_with 中必须忽略任意 --db-dir 指向
    let custom_dir = PathBuf::from(r"C:\Temp\UntrustedDbDir");
    let resolved_sys = resolve_service_db_path_with(
        Some(&custom_dir),
        true,
        None,
        Some(r"C:\Temp\EnvOverride"),
        &prod_ns,
    );
    if let Some(p) = resolved_sys {
        assert!(!p.starts_with(&custom_dir));
    }
}

#[test]
fn scm_session_lifecycle_and_memory_policy_contracts() {
    let controls = accepted_service_controls();
    assert_ne!(controls & SERVICE_ACCEPT_STOP, 0);
    assert_ne!(controls & SERVICE_ACCEPT_SHUTDOWN, 0);
    assert_ne!(controls & SERVICE_ACCEPT_SESSIONCHANGE, 0);
    assert_eq!(SERVICE_SHUTDOWN_HARD_TIMEOUT_MS, 6_000);

    assert!(should_stop_on_service_control(SERVICE_CONTROL_STOP));
    assert!(should_stop_on_service_control(SERVICE_CONTROL_SHUTDOWN));
    assert!(!should_stop_on_service_control(SERVICE_CONTROL_INTERROGATE));

    // 并发 RDP：Session 1 注销时 Session 2 仍在活动 -> 绝不误停服！
    let multi_rdp = [
        SessionDescriptor {
            session_id: 0,
            state: WTSDisconnected,
        },
        SessionDescriptor {
            session_id: 1,
            state: WTSActive,
        },
        SessionDescriptor {
            session_id: 2,
            state: WTSDisconnected,
        },
        SessionDescriptor {
            session_id: 3,
            state: WTSListen,
        },
        SessionDescriptor {
            session_id: 4,
            state: WTSIdle,
        },
    ];
    let rem_multi = count_remaining_interactive_sessions(&multi_rdp, 1);
    assert_eq!(rem_multi, 1);
    assert!(!should_stop_on_session_change(WTS_SESSION_LOGOFF, rem_multi));
    assert!(!should_stop_on_session_change(WTS_SESSION_LOGON, 0));

    // 仅当最后一个活跃交互会话注销（归零）时优雅停服
    let single_user = [
        SessionDescriptor {
            session_id: 0,
            state: WTSDisconnected,
        },
        SessionDescriptor {
            session_id: 1,
            state: WTSActive,
        },
    ];
    let rem_zero = count_remaining_interactive_sessions(&single_user, 1);
    assert_eq!(rem_zero, 0);
    assert!(should_stop_on_session_change(WTS_SESSION_LOGOFF, rem_zero));

    // 三档内存模式解析
    assert_eq!(
        ServiceMemoryMode::parse("full_resident"),
        ServiceMemoryMode::FullResident
    );
    assert_eq!(
        ServiceMemoryMode::parse("idle_trim"),
        ServiceMemoryMode::IdleTrim
    );
    assert_eq!(
        ServiceMemoryMode::parse("idle_stop"),
        ServiceMemoryMode::IdleStop
    );
    assert_eq!(
        ServiceMemoryMode::parse("unknown_val"),
        ServiceMemoryMode::IdleTrim
    );

    // HDD 严格禁止自动驱逐工作集，仅显式手动 trim 才允许
    assert!(!should_evict_working_set_to_pagefile(true, false));
    assert!(should_evict_working_set_to_pagefile(true, true));
    assert!(should_evict_working_set_to_pagefile(false, false));

    // 并发重查询配额：始终预留 2 控制槽，HDD<=2 / SSD<=4
    assert_eq!(
        compute_max_concurrent_heavy_queries(8, true),
        MAX_CONCURRENT_HEAVY_QUERIES_HDD
    );
    assert_eq!(
        compute_max_concurrent_heavy_queries(8, false),
        MAX_CONCURRENT_HEAVY_QUERIES_SSD
    );
    assert_eq!(compute_max_concurrent_heavy_queries(3, false), 1);

    // 闲置修剪准入与合作式让权检查点
    let eligible = IdleTrimEligibilityInput {
        is_manual_trim: false,
        service_running: true,
        search_index_ready: true,
        is_full_resident_mode: false,
        in_flight_user_queries: 0,
        rebuild_in_progress: false,
        snapshot_in_progress: false,
        initial_index_workers: 0,
        dynamic_index_workers: 0,
        now_tick_ms: 200_000,
        last_user_activity_tick_ms: 20_000,
        trim_threshold_ms: 120_000,
    };
    assert_eq!(
        evaluate_idle_trim_eligibility(&eligible),
        IdleTrimAbortReason::Allowed
    );

    let mut busy = eligible;
    busy.in_flight_user_queries = 1;
    assert_eq!(
        evaluate_idle_trim_eligibility(&busy),
        IdleTrimAbortReason::ActiveUserQuery
    );

    assert_eq!(
        evaluate_cooperative_trim_yield(&CooperativeTrimCheckpointInput {
            is_manual_trim: false,
            service_running: true,
            in_flight_user_queries: 0,
            rebuild_in_progress: false,
            snapshot_in_progress: false,
            initial_index_workers: 0,
            dynamic_index_workers: 0,
            start_activity_epoch: 4,
            current_activity_epoch: 5,
        }),
        IdleTrimAbortReason::ActivityEpochAdvanced
    );

    // QueryConcurrencyGate 槽位管控与取消抢占唤醒
    let gate = QueryConcurrencyGate::new();
    let l1 = gate
        .acquire_or_cancel(2, || false)
        .expect("slot 1 acquired");
    let l2 = gate
        .acquire_or_cancel(2, || false)
        .expect("slot 2 acquired");
    assert_eq!(gate.active_count(), 2);
    let cancelled_flag = AtomicBool::new(true);
    assert!(
        gate.acquire_or_cancel(2, || cancelled_flag.load(Ordering::Acquire))
            .is_none()
    );
    drop(l1);
    drop(l2);
    assert_eq!(gate.active_count(), 0);

    // 周期/关机落盘决策（Sidecar vs FullCompact）
    let periodic = decide_periodic_persistence_action(&PeriodicPersistenceInput {
        all_populated_volumes_mapped: true,
        any_unmapped_populated_volume: false,
        has_baseline_snapshot: true,
        existing_db_bytes: 16 * 1024 * 1024,
        delta_sidecar_bytes: 0,
        total_delta_records: 100,
        total_private_index_bytes: 64 * 1024 * 1024,
        meaningful_mutations_since_persist: 3_000,
        max_usn_span_since_persist_bytes: 512 * 1024,
        any_volume_near_usn_wrap: false,
        since_last_delta_or_full_save_ms: 10 * 60 * 1000,
        since_last_full_compact_ms: 60 * 60 * 1000,
    });
    assert_eq!(periodic, SnapshotPersistenceAction::SaveDeltaSidecar);

    let shut = decide_shutdown_persistence_action(&ShutdownPersistenceInput {
        force_save: false,
        has_baseline_snapshot: true,
        all_populated_volumes_mapped: true,
        any_unmapped_populated_volume: false,
        existing_db_bytes: 16 * 1024 * 1024,
        delta_sidecar_bytes: 0,
        total_delta_records: 10,
        total_private_index_bytes: 32 * 1024 * 1024,
        meaningful_mutations_since_persist: 5,
        max_usn_span_since_persist_bytes: 0,
        any_usn_advanced_since_persist: true,
    });
    assert_eq!(shut, SnapshotPersistenceAction::SaveDeltaSidecar);
}

#[test]
fn easydb03_and_easydl01_binary_roundtrip_corruption_and_empty_shell_guard() {
    // 严格核查二进制结构体字节布局（必须与 C++ 版 100% 字节对齐）
    assert_eq!(std::mem::size_of::<StoredFileRecord>(), 40);
    assert_eq!(STORED_FILE_RECORD_BYTES_V3, 40);
    assert_eq!(std::mem::size_of::<DbHeaderV3>(), 64);
    assert_eq!(std::mem::size_of::<DbVolumeDirectoryV3>(), 128);
    assert_eq!(std::mem::size_of::<DeltaHeaderV1>(), 64);

    let tmp = TempDirGuard::new("snapshot_v3");
    let db_path = tmp.path().join("Tools3000.db");

    // 构造 2 卷（含盘符卷 + 无盘符目录挂载卷 + >= 4GiB 大文件 + 中文宽字符文件名）
    let mut store_c = FileIndexStore::new(Some('C'), r"C:\".to_string());
    store_c.upsert(
        &FileRecordInit {
            frn: 100,
            parent_frn: 5,
            file_name: "Projects".to_string(),
            is_directory: true,
            file_attributes: 0x10,
            ..Default::default()
        },
        true,
        false,
    );
    store_c.upsert(
        &FileRecordInit {
            frn: 101,
            parent_frn: 100,
            file_name: "核心架构方案_2026.pdf".to_string(),
            is_directory: false,
            file_attributes: 0x20,
            file_size: 5 * 1024 * 1024 * 1024 + 777, // > 4GiB 溢出表测试
            creation_time: 133_500_000_000_000_000,
            last_write_time: 133_600_000_000_000_000,
        },
        true,
        false,
    );

    let mut store_mount = FileIndexStore::new(None, r"C:\Mounts\ArchiveVol".to_string());
    store_mount.upsert(
        &FileRecordInit {
            frn: 201,
            parent_frn: 5,
            file_name: "dataset.parquet".to_string(),
            is_directory: false,
            file_attributes: 0x20,
            file_size: 123_456,
            creation_time: 133_400_000_000_000_000,
            last_write_time: 133_450_000_000_000_000,
        },
        true,
        false,
    );

    let guid_bytes = parse_volume_guid_bytes(
        r"\\?\Volume{12345678-1234-5678-9abc-def012345678}\",
    )
    .expect("valid GUID");

    let inputs = [
        VolumeSnapshotInput {
            drive_letter: Some('C'),
            volume_serial: 0xA1B2_C3D4,
            last_usn: 4_096,
            usn_journal_id: 99_887_766,
            guid_bytes: Some(guid_bytes),
            store: &store_c,
        },
        VolumeSnapshotInput {
            drive_letter: None,
            volume_serial: 0x5566_7788,
            last_usn: 8_192,
            usn_journal_id: 11_223_344,
            guid_bytes: None,
            store: &store_mount,
        },
    ];

    let saved_hdr = save_snapshot_v3(&db_path, &inputs).expect("save EASYDB03");
    assert_eq!(saved_hdr.magic, DB_MAGIC_V3);
    assert_eq!(saved_hdr.version, DB_VERSION_V3);
    assert_eq!(saved_hdr.volume_count, 2);
    assert_eq!(saved_hdr.total_records, 3);

    let stats = inspect_snapshot_stats(&db_path);
    assert!(stats.exists);
    assert_eq!(stats.total_records, 3);
    assert_eq!(stats.volume_count, 2);

    // 往返加载并挂载只读基线 + CoW Delta 修改/删除
    let loaded = load_snapshot_v3(&db_path).expect("load EASYDB03");
    assert_eq!(loaded.volumes.len(), 2);
    let mut restored_c = FileIndexStore::new(Some('C'), r"C:\".to_string());
    restored_c.attach_baseline(Arc::clone(&loaded.volumes[0]));
    assert!(restored_c.is_baseline_active());
    assert_eq!(restored_c.live_count(), 2);

    let mut found_big = None;
    for slot in 0..restored_c.slot_count() {
        if let Some(item) = restored_c.materialize_slot(slot)
            && item.file_name == "核心架构方案_2026.pdf"
        {
            found_big = Some(item);
        }
    }
    let big = found_big.expect("roundtripped >=4GiB Chinese filename record");
    assert_eq!(big.file_size, 5 * 1024 * 1024 * 1024 + 777);
    assert_eq!(big.full_path, r"C:\Projects\核心架构方案_2026.pdf");

    // 防 0 记录空壳覆写健康库保护
    let empty_store = FileIndexStore::new(Some('C'), r"C:\".to_string());
    let empty_inputs = [VolumeSnapshotInput {
        drive_letter: Some('C'),
        volume_serial: 0,
        last_usn: 0,
        usn_journal_id: 0,
        guid_bytes: None,
        store: &empty_store,
    }];
    assert!(save_snapshot_v3(&db_path, &empty_inputs).is_err());
    assert_eq!(inspect_snapshot_stats(&db_path).total_records, 3);

    // 损坏魔数与截断数据必须安全拒载
    let raw_db = fs::read(&db_path).expect("read raw db");
    let mut bad_magic = raw_db.clone();
    bad_magic[0] ^= 0xFF;
    assert!(parse_snapshot_v3_bytes(&bad_magic).is_err());
    assert!(parse_snapshot_v3_bytes(&raw_db[..32]).is_err());

    // CoW Delta 增量记录 + 删除，然后编码 EASYDL01 侧车并双校验验证
    assert!(restored_c.erase(101));
    restored_c.upsert(
        &FileRecordInit {
            frn: 102,
            parent_frn: 100,
            file_name: "delta_new.rs".to_string(),
            is_directory: false,
            file_attributes: 0x20,
            file_size: 2048,
            creation_time: 133_700_000_000_000_000,
            last_write_time: 133_700_000_000_000_000,
        },
        true,
        false,
    );
    assert_eq!(restored_c.live_count(), 2); // 2 - 1 + 1

    let delta_bytes = encode_delta_sidecar_bytes(
        saved_hdr.timestamp,
        stats.file_size,
        &[DeltaVolumeInput {
            drive_letter: Some('C'),
            volume_serial: 0xA1B2_C3D4,
            usn_journal_id: 99_887_766,
            last_usn: 4_200,
            store: &restored_c,
        }],
    )
    .expect("encode EASYDL01");

    let parsed_delta =
        parse_delta_sidecar_bytes(&delta_bytes, saved_hdr.timestamp, stats.file_size)
            .expect("parse EASYDL01");
    assert_eq!(parsed_delta.header.magic, DELTA_MAGIC_V1);
    assert_eq!(parsed_delta.header.version, DELTA_VERSION_V1);
    assert_eq!(parsed_delta.volumes.len(), 1);
    assert_eq!(parsed_delta.volumes[0].deleted_frns, vec![101]);
    assert!(
        parsed_delta.volumes[0]
            .live_records
            .iter()
            .any(|(r, _)| r.frn == 102 && r.file_name == "delta_new.rs")
    );

    // 基线指纹失配拒载
    assert!(parse_delta_sidecar_bytes(&delta_bytes, saved_hdr.timestamp + 1, stats.file_size).is_err());
    // 载荷比特翻转（CRC32 + FNV-1a 双校验）必须拒载
    let mut corrupted_delta = delta_bytes.clone();
    let last_idx = corrupted_delta.len() - 1;
    corrupted_delta[last_idx] ^= 0x01;
    assert!(parse_delta_sidecar_bytes(&corrupted_delta, saved_hdr.timestamp, stats.file_size).is_err());

    // USN Journal ID 失配检查
    assert!(should_rebuild_for_usn_journal_id_mismatch(100, 200));
    assert!(!should_rebuild_for_usn_journal_id_mismatch(100, 100));
    assert!(!should_rebuild_for_usn_journal_id_mismatch(0, 200));
}

#[test]
fn sensitive_path_guard_cross_account_acl_and_volume_mount_helpers() {
    assert_eq!(SENSITIVE_CREDENTIAL_FILE_NAMES.len(), 29);
    assert_eq!(SENSITIVE_CREDENTIAL_DIR_MARKERS.len(), 30);

    // 敏感文件名 + 浏览器/DPAPI 目录边界零句柄跳过
    assert!(should_skip_metadata_handle_touch(
        "Login Data",
        r"C:\Users\alice\AppData\Local\Google\Chrome\User Data\Default\Login Data"
    ));
    assert!(is_sensitive_credential_path(
        r"C:\Users\alice\AppData\Roaming\Microsoft\Protect\S-1-5-21-1\cred"
    ));
    assert!(is_sensitive_credential_path(
        r"C:\Users\alice\AppData\Local\Microsoft\Edge\User Data\Local State"
    ));
    assert!(!is_sensitive_credential_path(
        r"C:\Users\alice\Documents\quarterly_report.docx"
    ));

    // 外部 API 额外凭证拦截（.ssh / .aws / .env / id_rsa）
    assert!(is_sensitive_credential_path_external(
        r"C:\Users\alice\.ssh\id_rsa"
    ));
    assert!(is_sensitive_credential_path_external(
        r"C:\Users\alice\.aws\credentials"
    ));
    assert!(is_sensitive_credential_path_external(
        r"C:\Work\service\.env.production"
    ));
    assert!(!is_sensitive_credential_path_external(
        r"C:\Work\service\src\main.rs"
    ));
    assert!(is_external_client_source("external_cli"));
    assert!(is_external_client_source("external_mcp"));
    assert!(!is_external_client_source("ui"));
    assert!(is_action_allowed_for_external("getDbStats"));
    assert!(is_action_allowed_for_external("getIndexGeneration"));
    assert!(!is_action_allowed_for_external("openViewport"));
    assert!(!is_action_allowed_for_external("shutdown"));
    assert!(!is_action_allowed_for_external("saveSnapshot"));
    assert!(!is_action_allowed_for_external("clearSearchHistory"));
    assert!(!is_action_allowed_for_external("folderIndexCommit"));

    // 跨账户隔离：标准用户 Alice 只能看自己的 C:\Users\Alice\ 与公共目录，严禁看 Bob
    let alice = PipeClientAuthSession::synthetic_for_test(
        "S-1-5-21-1-2-3-1001",
        false,
        r"C:\Users\",
        r"C:\Users\Alice\",
    );
    assert!(is_path_allowed_for_client(
        r"C:\Users\Alice\Documents\plan.md",
        &alice
    ));
    assert!(is_path_allowed_for_client(
        r"C:\Users\Public\Desktop\tool.lnk",
        &alice
    ));
    assert!(is_path_allowed_for_client(r"D:\Shared\notes.txt", &alice));
    assert!(!is_path_allowed_for_client(
        r"C:\Users\Bob\Desktop\secret.txt",
        &alice
    ));

    // 管理员允许访问全盘
    let admin = PipeClientAuthSession::synthetic_for_test(
        "S-1-5-21-1-2-3-500",
        true,
        r"C:\Users\",
        r"C:\Users\Admin\",
    );
    assert!(is_path_allowed_for_client(
        r"C:\Users\Bob\Desktop\secret.txt",
        &admin
    ));

    // 卷挂载路径与键归一化
    assert_eq!(normalize_mount_root("d:/").as_deref(), Some(r"D:\"));
    assert_eq!(
        normalize_mount_root(r"c:\Mounts\Data\").as_deref(),
        Some(r"C:\Mounts\Data\")
    );
    assert_eq!(format_mount_display_path(r"D:\"), r"D:\");
    assert_eq!(make_volume_key(Some('D'), r"D:\"), "D");
    assert_eq!(
        make_volume_key(None, r"C:\Mounts\Data"),
        r"c:\mounts\data"
    );
    assert_eq!(
        normalize_exclude_volume_token("d:").as_deref(),
        Some("D")
    );
    assert_eq!(
        make_external_folder_volume_key(r"D:\Repo\Tools3000\").as_deref(),
        Some(r"ext:d:\repo\tools3000")
    );
    assert_eq!(
        select_primary_mount_path(&[r"C:\Mounts\Vol1\".to_string(), r"E:\".to_string()]),
        Some((r"E:\".to_string(), Some('E')))
    );
}

#[test]
fn folder_roots_with_multibyte_names_do_not_panic() {
    // 含固定字节偏移（第 7 / 8 字节）落在多字节字符中间的路径
    for (raw, root, key) in [
        (r"\\nas\中文共享", r"\\nas\中文共享\", r"ext:\\nas\中文共享"),
        (r"\\服务器\共享", r"\\服务器\共享\", r"ext:\\服务器\共享"),
        (r"D:\资料", r"D:\资料\", r"ext:d:\资料"),
        (r"C:\写真", r"C:\写真\", r"ext:c:\写真"),
        (r"\\?\C:\日本語", r"C:\日本語\", r"ext:c:\日本語"),
        (r"\\?\unc\nas\中文", r"\\nas\中文\", r"ext:\\nas\中文"),
    ] {
        assert_eq!(normalize_folder_root(raw).as_deref(), Some(root), "{raw}");
        assert_eq!(
            make_external_folder_volume_key(raw).as_deref(),
            Some(key),
            "{raw}"
        );
        assert_eq!(is_unc_path(raw), root.starts_with(r"\\"), "{raw}");
    }
}
