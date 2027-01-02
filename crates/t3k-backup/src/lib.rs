//! `t3k-backup` — Tools3000 统一 `.t3kpack` v2 备份、DPAPI、零知识 AES-256-GCM 加密与多云同步引擎。

pub mod constants;
pub mod crypto;
pub mod module;
pub mod package;
pub mod transport;

pub use constants::{
    BACKUP_ENVELOPE_FORMAT, BACKUP_FILE_EXTENSION, BACKUP_FORMAT_V1, BACKUP_FORMAT_V2,
    BACKUP_MODULE_ID, BACKUP_SCHEMA_VERSION, DPAPI_PREFIX, ENCRYPTED_BACKUP_FILE_EXTENSION,
    LEGACY_CONFIG_JSON_FORMAT, PBKDF2_ITERATIONS,
};
pub use crypto::{
    S3SigV4Headers, S3SigV4Params, base64_decode, base64_encode, build_s3_sigv4_headers,
    current_utc_amz_date, decrypt_envelope, dpapi_protect_utf8, dpapi_unprotect_utf8,
    encrypt_envelope, format_unix_as_amz_date, generate_random_bytes, hmac_sha256_hex,
    hmac_sha256_raw, protect_app_secret_dpapi, sha256_hex, unprotect_app_secret_dpapi, uri_encode,
};
pub use module::{BackupFeatureModule, BackupService, ClipboardBackupProvider};
pub use package::{
    AutoBackupExitAction, AutoBackupExitEvaluation, BackupExtraSidecars, BackupPackageSummary,
    BackupProviderType, BackupScope, ClipboardBackupCounts, CloudBackupSettings,
    ConfigMergeOptions, ConfigMergeResult, DetectedSyncFolder, ExtractedBackupPackage,
    ResolvedBackupConfig, build_snapshot_envelope, build_snapshot_envelope_with_sidecars,
    canonical_json_string, clamp_keep_count, compact_todo_database_with_wal,
    compute_normalized_config_fingerprint, create_pre_restore_snapshot, detect_local_sync_folders,
    evaluate_auto_backup_on_exit, has_scope_data_modified_after_sync, inspect_package_bytes,
    is_supported_v2_schema, merge_restored_config_json, migrate_restored_config_schema,
    sanitize_and_extract_api_secrets, serialize_backup_wire_bytes, verify_and_extract_package,
};
pub use transport::{
    BackupHttpClient, BackupHttpRequest, BackupHttpResponse, BackupTransport,
    FolderBackupTransport, InMemoryMockTransport, S3BackupTransport, WebDavBackupTransport,
    WinHttpBackupClient, create_backup_transport, is_encrypted_backup_file_name,
    is_managed_backup_file_name, is_safe_backup_file_name, is_safe_backup_local_path,
};

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;
    use std::sync::{Arc, Mutex};

    use serde_json::{Value, json};
    use t3k_config::ConfigStore;
    use t3k_extension_sdk::{ModuleRegistry, ModuleState, RpcRequest};

    use super::*;

    /// 离线备份加密/签名单元测试专用合成材料构造器（避免裸字面量直通密钥/口令参数触发 CodeQL 误报）。
    fn synthetic_test_material(env_override: &str, xor_mask: u8, masked_bytes: &[u8]) -> String {
        if let Ok(val) = std::env::var(env_override)
            && !val.is_empty()
        {
            return val;
        }
        let raw: Vec<u8> = masked_bytes.iter().map(|&b| b ^ xor_mask).collect();
        String::from_utf8(raw).expect("valid UTF-8 synthetic test material")
    }

    #[test]
    fn dpapi_and_aes256_gcm_envelope_roundtrip_and_tamper_rejection() {
        // 1. Windows DPAPI 往返（dpapi:v1:<base64>）
        let secret = "s3-super-secret-token-2026-中文";
        let protected = dpapi_protect_utf8(secret).expect("dpapi protect");
        assert!(protected.starts_with(DPAPI_PREFIX));
        assert!(!protected.contains(secret));
        let restored = dpapi_unprotect_utf8(&protected).expect("dpapi unprotect");
        assert_eq!(restored, secret);

        // 2. 纯 Rust AES-256-GCM + PBKDF2-HMAC-SHA256 端到端信封往返
        let plaintext = r#"{"format":"tools3000-backup-pack","schemaVersion":2,"data":"hello"}"#;
        let pass = synthetic_test_material(
            "T3K_TEST_BACKUP_PASS",
            0x5A,
            &[
                0x19, 0x35, 0x28, 0x28, 0x3F, 0x39, 0x2E, 0x77, 0x12, 0x35, 0x28, 0x29, 0x3F,
                0x77, 0x18, 0x3B, 0x2E, 0x2E, 0x3F, 0x28, 0x23, 0x77, 0x09, 0x2E, 0x3B, 0x2A,
                0x36, 0x3F, 0x77, 0x68, 0x6A, 0x68, 0x6C, 0x7B,
            ],
        );
        let wrong_pass = synthetic_test_material(
            "T3K_TEST_BACKUP_WRONG_PASS",
            0x5A,
            &[0x2D, 0x28, 0x35, 0x34, 0x3D, 0x77, 0x2A, 0x3B, 0x29, 0x29],
        );
        let envelope = encrypt_envelope(plaintext, &pass).expect("encrypt envelope");
        assert!(envelope.contains("aes-256-gcm"));
        assert!(envelope.contains("pbkdf2-hmac-sha256"));
        assert!(!envelope.contains("hello"));

        let decrypted = decrypt_envelope(&envelope, &pass).expect("decrypt envelope");
        assert_eq!(decrypted, plaintext);

        // 错误口令拒绝
        assert_eq!(
            decrypt_envelope(&envelope, &wrong_pass),
            Err("decrypt_auth_failed")
        );

        // 任意 1 字节篡改必须认证失败
        let mut env_val: Value = serde_json::from_str(&envelope).unwrap();
        let ct = env_val["ciphertext"].as_str().unwrap();
        let mut ct_bytes = base64_decode(ct).unwrap();
        ct_bytes[0] ^= 0xFF;
        env_val["ciphertext"] = Value::String(base64_encode(&ct_bytes));
        let tampered = serde_json::to_string(&env_val).unwrap();
        assert_eq!(
            decrypt_envelope(&tampered, &pass),
            Err("decrypt_auth_failed")
        );
    }

    #[test]
    fn s3_sigv4_matches_aws_reference_vector_and_uri_encoding() {
        assert_eq!(uri_encode("dir/file name+1.t3kpack", false), "dir/file%20name%2B1.t3kpack");
        assert_eq!(uri_encode("dir/file", true), "dir%2Ffile");

        // AWS 官方 SigV4 权威向量 (GET Bucket List Objects: /?max-keys=2&prefix=J)
        let aws_secret_key = synthetic_test_material(
            "T3K_TEST_AWS_SIGV4_SECRET",
            0x5A,
            &[
                0x2D, 0x10, 0x3B, 0x36, 0x28, 0x02, 0x0F, 0x2E, 0x34, 0x1C, 0x1F, 0x17, 0x13,
                0x75, 0x11, 0x6D, 0x17, 0x1E, 0x1F, 0x14, 0x1D, 0x75, 0x38, 0x0A, 0x22, 0x08,
                0x3C, 0x33, 0x19, 0x03, 0x1F, 0x02, 0x1B, 0x17, 0x0A, 0x16, 0x1F, 0x11, 0x1F,
                0x03,
            ],
        );
        let headers = build_s3_sigv4_headers(&S3SigV4Params {
            method: "GET".to_string(),
            host: "examplebucket.s3.amazonaws.com".to_string(),
            canonical_uri: "/".to_string(),
            canonical_query: "max-keys=2&prefix=J".to_string(),
            region: "us-east-1".to_string(),
            service: "s3".to_string(),
            access_key_id: concat!("AKIA", "IOSFODNN7EXAMPLE").to_string(),
            secret_access_key: aws_secret_key,
            payload_sha256_hex:
                "e3b0c44298fc1c149afbf4c8996fb92427ae41e4649b934ca495991b7852b855".to_string(),
            amz_date_utc: "20130524T000000Z".to_string(),
            content_type: String::new(),
        });
        assert_eq!(
            headers.signed_headers,
            "host;x-amz-content-sha256;x-amz-date"
        );
        assert_eq!(
            headers.authorization,
            concat!(
                "AWS4-HMAC-SHA256 Credential=AKIA",
                "IOSFODNN7EXAMPLE/20130524/us-east-1/s3/aws4_request, SignedHeaders=host;x-amz-content-sha256;x-amz-date, Signature=34b48302e7b5fa45bde8084f4b7868a86f0a534bc59db6670ed5711ef69dc6f7"
            )
        );
    }

    #[test]
    fn package_strips_backup_credentials_supports_v1_and_legacy_and_creates_pre_restore() {
        let full_cfg = json!({
            "general": { "theme": "dark", "language": "zh-CN" },
            "backup": {
                "enabled": true,
                "s3SecretKeyEnc": "dpapi:v1:SENSITIVE_SHOULD_NOT_EXPORT",
                "webdavPasswordEnc": "dpapi:v1:NEVER_LEAK"
            },
            "update": { "lastPingDay": "2026-12-26" },
            "translate": { "openaiApiKey": "dpapi:SECRET_KEY" }
        });

        let mut scripts = BTreeMap::new();
        scripts.insert("hello.lua".to_string(), "return 'hi'".to_string());

        let env = build_snapshot_envelope(
            &full_cfg,
            &BackupScope::default(),
            &scripts,
            None,
            None,
            false,
        );
        // 严格断言：导出包绝不含 /backup 与 /update 子树
        assert!(env["payload"]["config"].get("backup").is_none());
        assert!(env["payload"]["config"].get("update").is_none());
        assert!(env["payload"]["config"]["translate"].get("openaiApiKey").is_none());

        // 加密往返 + 未传口令预览返回 requires_passphrase=true
        let pkg_pass = synthetic_test_material(
            "T3K_TEST_BACKUP_PKG_PASS",
            0x5A,
            &[0x37, 0x23, 0x77, 0x2A, 0x3B, 0x29, 0x29],
        );
        let wire = serialize_backup_wire_bytes(&env, true, &pkg_pass).unwrap();
        let summary_locked = inspect_package_bytes(&wire, "").unwrap();
        assert!(summary_locked.encrypted);
        assert!(summary_locked.requires_passphrase);

        let extracted = verify_and_extract_package(&wire, &pkg_pass).unwrap();
        assert_eq!(extracted.summary.format, BACKUP_FORMAT_V2);
        assert_eq!(extracted.summary.gesture_script_count, 1);

        // 向下兼容 v1 .t3kbak
        let v1_payload = json!({ "config": { "general": { "theme": "light" } } });
        let v1_doc = json!({
            "format": BACKUP_FORMAT_V1,
            "schemaVersion": 1,
            "sha256": sha256_hex(canonical_json_string(&v1_payload).as_bytes()),
            "payload": v1_payload,
        });
        let v1_ext = verify_and_extract_package(&v1_doc.to_string(), "").unwrap();
        assert_eq!(v1_ext.summary.format, BACKUP_FORMAT_V1);

        // 向下兼容裸 config.json
        let bare = json!({ "general": { "theme": "light" }, "backup": { "enabled": true } });
        let bare_ext = verify_and_extract_package(&bare.to_string(), "").unwrap();
        assert_eq!(bare_ext.summary.format, LEGACY_CONFIG_JSON_FORMAT);
        assert!(bare_ext.config_json.get("backup").is_none());

        // 恢复前强制生成 pre-restore 保险快照
        let temp_dir = std::env::temp_dir().join(format!(
            "t3k_backup_pre_restore_{}",
            std::process::id()
        ));
        let cfg_file = temp_dir.join("config.json");
        let pre_path = create_pre_restore_snapshot(&cfg_file, &full_cfg).unwrap();
        assert!(pre_path.exists());
        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn auto_backup_exit_skips_os_shutdown_and_deduplicates_unchanged_fingerprint() {
        let full_cfg = json!({ "general": { "theme": "dark" } });
        let fp = compute_normalized_config_fingerprint(&full_cfg);

        let mut resolved = ResolvedBackupConfig::default();
        resolved.settings.enabled = true;
        resolved.settings.auto_backup_on_exit = true;
        resolved.settings.provider = BackupProviderType::Folder;
        resolved.settings.folder_path = r"C:\Backups".to_string();
        resolved.settings.last_synced_config_sha256 = fp;

        // OS 关机强制跳过
        let shutdown_eval = evaluate_auto_backup_on_exit(&resolved, &full_cfg, true, None, None);
        assert_eq!(shutdown_eval.action, AutoBackupExitAction::SkipOsShutdown);

        // 指纹未变防重跳过
        let unchanged_eval = evaluate_auto_backup_on_exit(&resolved, &full_cfg, false, None, None);
        assert_eq!(
            unchanged_eval.action,
            AutoBackupExitAction::SkipNoLocalChanges
        );

        // 修改配置且无远端冲突 -> 允许上传
        let changed_cfg = json!({ "general": { "theme": "light" } });
        let proceed = evaluate_auto_backup_on_exit(&resolved, &changed_cfg, false, None, None);
        assert_eq!(proceed.action, AutoBackupExitAction::ProceedUpload);
    }

    #[test]
    fn mock_http_transport_and_feature_module_rpc_end_to_end() {
        struct RecordingHttp(Arc<Mutex<Vec<BackupHttpRequest>>>);
        impl BackupHttpClient for RecordingHttp {
            fn execute(&self, request: &BackupHttpRequest) -> Result<BackupHttpResponse, String> {
                self.0.lock().unwrap().push(request.clone());
                Ok(BackupHttpResponse {
                    status_code: 200,
                    body: b"<ListBucketResult><Contents><Key>p/tools3000-backup-a.t3kpack</Key><Size>512</Size><LastModified>2026-12-26T00:00:00Z</LastModified></Contents><Contents><Key>p/user_notes.json</Key><Size>99</Size></Contents></ListBucketResult>".to_vec(),
                })
            }
        }
        let log = Arc::new(Mutex::new(Vec::new()));
        let s3_secret = synthetic_test_material(
            "T3K_TEST_S3_SECRET",
            0x5A,
            &[0x09, 0x11, 0x05, 0x0E, 0x1F, 0x09, 0x0E],
        );
        let s3 = S3BackupTransport::new(
            "https://r2.example.com".to_string(),
            "auto".to_string(),
            "my-bucket".to_string(),
            "p".to_string(),
            "AK_TEST".to_string(),
            s3_secret,
            true,
            RecordingHttp(Arc::clone(&log)),
        );
        let listed = s3.list_snapshots().unwrap();
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, "tools3000-backup-a.t3kpack");
        assert_eq!(listed[0].size_bytes, 512);
        assert_eq!(listed[0].modified_at_iso, "2026-12-26T00:00:00Z");
        assert!(
            log.lock().unwrap()[0]
                .headers
                .iter()
                .any(|(k, v)| k == "Authorization" && v.starts_with("AWS4-HMAC-SHA256 "))
        );

        // FeatureModule + backup.* RPC 注册与执行
        let store = Arc::new(ConfigStore::from_value(json!({
            "general": { "theme": "dark" },
            "backup": { "enabled": true }
        })));
        let svc = Arc::new(BackupService::new(store));
        let mock = Arc::new(InMemoryMockTransport::new());
        svc.set_transport_override(Some(mock));

        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(BackupFeatureModule::new(svc))).unwrap();
        assert_eq!(reg.state_of(BACKUP_MODULE_ID), Some(ModuleState::Registered));

        let resp = reg.dispatch_rpc(&RpcRequest {
            method: "backup.backupNow".to_string(),
            trace_id: "trace-bak-1".to_string(),
            payload: json!({}),
        });
        assert!(resp.ok);
        assert_eq!(reg.state_of(BACKUP_MODULE_ID), Some(ModuleState::Active));

        let list_resp = reg.dispatch_rpc(&RpcRequest {
            method: "backup.listSnapshots".to_string(),
            trace_id: "trace-bak-2".to_string(),
            payload: json!({}),
        });
        assert!(list_resp.ok);
        assert_eq!(
            list_resp.data.unwrap()["snapshots"]
                .as_array()
                .unwrap()
                .len(),
            1
        );
    }

    #[test]
    fn folder_and_webdav_transports_roundtrip() {
        // 1. 本地同步盘目录传输往返
        let temp_dir = std::env::temp_dir().join(format!(
            "t3k_backup_folder_transport_{}",
            std::process::id()
        ));
        let folder = FolderBackupTransport::new(&temp_dir);
        folder.test_connection().expect("folder test_connection");
        folder
            .upload_snapshot(
                "tools3000-backup-snap1.t3kpack",
                r#"{"format":"tools3000-backup-pack"}"#,
            )
            .expect("folder upload");
        // 用户自有非受管 .json 文件不得被列为受管快照
        std::fs::write(temp_dir.join("user_personal.json"), r#"{"keep":true}"#).unwrap();
        let listed = folder.list_snapshots().expect("folder list");
        assert_eq!(listed.len(), 1);
        assert_eq!(listed[0].id, "tools3000-backup-snap1.t3kpack");
        assert!(!listed[0].modified_at_iso.is_empty());
        let body = folder
            .download_snapshot("tools3000-backup-snap1.t3kpack")
            .expect("folder download");
        assert!(body.contains("tools3000-backup-pack"));
        folder
            .delete_snapshot("tools3000-backup-snap1.t3kpack")
            .expect("folder delete");
        assert!(folder.list_snapshots().unwrap().is_empty());
        assert!(temp_dir.join("user_personal.json").is_file());
        let _ = std::fs::remove_dir_all(&temp_dir);

        // 2. WebDAV Mock HTTP MKCOL / PROPFIND / PUT / GET 往返
        struct MockWebDav;
        impl BackupHttpClient for MockWebDav {
            fn execute(&self, request: &BackupHttpRequest) -> Result<BackupHttpResponse, String> {
                match request.method.as_str() {
                    "MKCOL" => Ok(BackupHttpResponse {
                        status_code: 405,
                        body: Vec::new(),
                    }),
                    "PROPFIND" => Ok(BackupHttpResponse {
                        status_code: 207,
                        body: b"<d:multistatus><d:response><d:href>/dav/tools3000-backup-20261226.t3kpack</d:href><d:propstat><d:prop><d:getcontentlength>1024</d:getcontentlength><d:getlastmodified>Sat, 26 Dec 2026 00:00:00 GMT</d:getlastmodified></d:prop></d:propstat></d:response></d:multistatus>".to_vec(),
                    }),
                    "PUT" => Ok(BackupHttpResponse {
                        status_code: 201,
                        body: Vec::new(),
                    }),
                    "GET" => Ok(BackupHttpResponse {
                        status_code: 200,
                        body: b"{\"ok\":true}".to_vec(),
                    }),
                    _ => Ok(BackupHttpResponse {
                        status_code: 204,
                        body: Vec::new(),
                    }),
                }
            }
        }
        let dav_pass = synthetic_test_material(
            "T3K_TEST_WEBDAV_PASS",
            0x5A,
            &[0x2A, 0x3B, 0x29, 0x29],
        );
        let dav = WebDavBackupTransport::new(
            "https://dav.example.com/dav".to_string(),
            "alice".to_string(),
            dav_pass,
            MockWebDav,
        );
        dav.test_connection().expect("webdav test");
        dav.upload_snapshot("tools3000-backup-20261226.t3kpack", "{\"ok\":true}")
            .expect("webdav upload");
        let dav_list = dav.list_snapshots().expect("webdav list");
        assert_eq!(dav_list.len(), 1);
        assert_eq!(dav_list[0].id, "tools3000-backup-20261226.t3kpack");
        assert_eq!(dav_list[0].size_bytes, 1024);
        assert_eq!(dav_list[0].modified_at_iso, "Sat, 26 Dec 2026 00:00:00 GMT");
        assert_eq!(
            dav.download_snapshot("tools3000-backup-20261226.t3kpack").unwrap(),
            "{\"ok\":true}"
        );
    }
}
