//! `BackupService` 门面与 `t3k-extension-sdk::FeatureModule` 实现（注册 `backup.*` RPC）。

use std::collections::BTreeMap;
use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_extension_sdk::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, FaultDomain, FeatureModule,
    ModuleDescriptor, RpcError, RpcRegistrationError, RpcRouter,
};
use t3k_logging::t3k_info;

use crate::constants::{
    BACKUP_FILE_EXTENSION, BACKUP_FILE_PREFIX, BACKUP_MODULE_ID, ENCRYPTED_BACKUP_FILE_EXTENSION,
};
use crate::crypto::{dpapi_protect_utf8, dpapi_unprotect_utf8, format_unix_as_amz_date};
use crate::package::{
    BackupProviderType, BackupScope, CloudBackupSettings, ConfigMergeOptions, ResolvedBackupConfig,
    build_snapshot_envelope, clamp_keep_count, compute_normalized_config_fingerprint,
    create_pre_restore_snapshot, inspect_package_bytes, merge_restored_config_json,
    serialize_backup_wire_bytes, verify_and_extract_package,
};
use crate::transport::{BackupTransport, create_backup_transport};

/// 配置备份领域服务门面。
pub struct BackupService {
    config: Arc<ConfigStore>,
    config_file_path: Mutex<Option<PathBuf>>,
    transport_override: Mutex<Option<Arc<dyn BackupTransport>>>,
}

impl BackupService {
    pub fn new(config: Arc<ConfigStore>) -> Self {
        Self {
            config,
            config_file_path: Mutex::new(None),
            transport_override: Mutex::new(None),
        }
    }

    pub fn set_config_file_path(&self, path: PathBuf) {
        let mut guard = match self.config_file_path.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *guard = Some(path);
    }

    pub fn set_transport_override(&self, transport: Option<Arc<dyn BackupTransport>>) {
        let mut guard = match self.transport_override.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *guard = transport;
    }

    /// 读取脱敏云备份设置（绝不回传明文密码/秘钥/口令）。
    pub fn get_settings(&self) -> CloudBackupSettings {
        let defaults = CloudBackupSettings::default();
        let provider_raw: String = self.config.get_or("/backup/provider", "folder".to_string());
        let parsed = BackupProviderType::parse(&provider_raw);
        let provider = if parsed == BackupProviderType::None {
            BackupProviderType::Folder
        } else {
            parsed
        };
        let scope = self
            .config
            .get_value("/backup/scope")
            .and_then(|v| serde_json::from_value::<BackupScope>(v).ok())
            .map(|sc| sc.sanitized())
            .unwrap_or(defaults.scope);

        CloudBackupSettings {
            enabled: self.config.get_or("/backup/enabled", false),
            provider,
            auto_backup_on_exit: self.config.get_or("/backup/autoBackupOnExit", false),
            keep_count: clamp_keep_count(
                self.config.get_or("/backup/keepCount", defaults.keep_count),
            ),
            encryption_enabled: self.config.get_or("/backup/encryptionEnabled", false),
            scope,
            folder_path: self.config.get_or("/backup/folderPath", String::new()),
            webdav_url: self.config.get_or("/backup/webdavUrl", String::new()),
            webdav_username: self.config.get_or("/backup/webdavUsername", String::new()),
            has_webdav_password: !self
                .config
                .get_or("/backup/webdavPasswordEnc", String::new())
                .is_empty(),
            s3_endpoint: self.config.get_or("/backup/s3Endpoint", String::new()),
            s3_region: self.config.get_or("/backup/s3Region", "auto".to_string()),
            s3_bucket: self.config.get_or("/backup/s3Bucket", String::new()),
            s3_prefix: self
                .config
                .get_or("/backup/s3Prefix", "tools3000-backups/".to_string()),
            s3_access_key_id: self.config.get_or("/backup/s3AccessKeyId", String::new()),
            s3_force_path_style: self.config.get_or("/backup/s3ForcePathStyle", true),
            has_s3_secret_key: !self
                .config
                .get_or("/backup/s3SecretKeyEnc", String::new())
                .is_empty(),
            has_encryption_passphrase: !self
                .config
                .get_or("/backup/encryptionPassphraseEnc", String::new())
                .is_empty(),
            last_synced_snapshot_id: self
                .config
                .get_or("/backup/lastSyncedSnapshotId", String::new()),
            last_synced_config_sha256: self
                .config
                .get_or("/backup/lastSyncedConfigSha256", String::new()),
            ..defaults
        }
    }

    /// 保存云备份设置并强制使用 Windows DPAPI 加密凭据落盘。
    pub fn save_settings_from_json(&self, params: &Value) -> Result<CloudBackupSettings, String> {
        let mut s = self.get_settings();
        if let Some(obj) = params.as_object() {
            if let Some(v) = obj.get("enabled").and_then(Value::as_bool) {
                s.enabled = v;
            }
            if let Some(p) = obj.get("provider").and_then(Value::as_str) {
                let parsed = BackupProviderType::parse(p);
                if parsed != BackupProviderType::None {
                    s.provider = parsed;
                }
            }
            if let Some(v) = obj.get("autoBackupOnExit").and_then(Value::as_bool) {
                s.auto_backup_on_exit = v;
            }
            if let Some(v) = obj.get("keepCount").and_then(Value::as_i64) {
                s.keep_count = clamp_keep_count(v as i32);
            }
            if let Some(v) = obj.get("encryptionEnabled").and_then(Value::as_bool) {
                s.encryption_enabled = v;
            }
            if let Some(v) = obj.get("folderPath").and_then(Value::as_str) {
                s.folder_path = v.trim().to_string();
            }
            if let Some(v) = obj.get("webdavUrl").and_then(Value::as_str) {
                s.webdav_url = v.trim().to_string();
            }
            if let Some(v) = obj.get("webdavUsername").and_then(Value::as_str) {
                s.webdav_username = v.trim().to_string();
            }
            if let Some(v) = obj.get("s3Endpoint").and_then(Value::as_str) {
                s.s3_endpoint = v.trim().to_string();
            }
            if let Some(v) = obj.get("s3Region").and_then(Value::as_str) {
                s.s3_region = v.trim().to_string();
            }
            if let Some(v) = obj.get("s3Bucket").and_then(Value::as_str) {
                s.s3_bucket = v.trim().to_string();
            }
            if let Some(v) = obj.get("s3Prefix").and_then(Value::as_str) {
                s.s3_prefix = v.trim().to_string();
            }
            if let Some(v) = obj.get("s3AccessKeyId").and_then(Value::as_str) {
                s.s3_access_key_id = v.trim().to_string();
            }
            if let Some(v) = obj.get("s3ForcePathStyle").and_then(Value::as_bool) {
                s.s3_force_path_style = v;
            }
            if let Some(scope_val) = obj.get("scope")
                && let Ok(parsed_scope) = serde_json::from_value::<BackupScope>(scope_val.clone())
            {
                s.scope = parsed_scope.sanitized();
            }

            if obj
                .get("clearWebdavPassword")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                self.config
                    .set_value("/backup/webdavPasswordEnc", Value::String(String::new()))?;
            } else if let Some(pw) = obj.get("webdavPassword").and_then(Value::as_str)
                && !pw.is_empty()
            {
                let enc = dpapi_protect_utf8(pw).map_err(str::to_string)?;
                self.config
                    .set_value("/backup/webdavPasswordEnc", Value::String(enc))?;
            }

            if obj
                .get("clearS3SecretKey")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                self.config
                    .set_value("/backup/s3SecretKeyEnc", Value::String(String::new()))?;
            } else if let Some(sk) = obj.get("s3SecretKey").and_then(Value::as_str)
                && !sk.is_empty()
            {
                let enc = dpapi_protect_utf8(sk).map_err(str::to_string)?;
                self.config
                    .set_value("/backup/s3SecretKeyEnc", Value::String(enc))?;
            }

            if obj
                .get("clearEncryptionPassphrase")
                .and_then(Value::as_bool)
                .unwrap_or(false)
            {
                self.config.set_value(
                    "/backup/encryptionPassphraseEnc",
                    Value::String(String::new()),
                )?;
            } else if let Some(pp) = obj.get("encryptionPassphrase").and_then(Value::as_str)
                && !pp.is_empty()
            {
                let enc = dpapi_protect_utf8(pp).map_err(str::to_string)?;
                self.config
                    .set_value("/backup/encryptionPassphraseEnc", Value::String(enc))?;
            }
        }

        let scope_json = serde_json::to_value(&s.scope).map_err(|e| e.to_string())?;
        self.config
            .set_value("/backup/enabled", Value::Bool(s.enabled))?;
        self.config.set_value(
            "/backup/provider",
            Value::String(s.provider.as_str().to_string()),
        )?;
        self.config.set_value(
            "/backup/autoBackupOnExit",
            Value::Bool(s.auto_backup_on_exit),
        )?;
        self.config
            .set_value("/backup/keepCount", Value::from(s.keep_count))?;
        self.config.set_value(
            "/backup/encryptionEnabled",
            Value::Bool(s.encryption_enabled),
        )?;
        self.config.set_value("/backup/scope", scope_json)?;
        self.config
            .set_value("/backup/folderPath", Value::String(s.folder_path))?;
        self.config
            .set_value("/backup/webdavUrl", Value::String(s.webdav_url))?;
        self.config
            .set_value("/backup/webdavUsername", Value::String(s.webdav_username))?;
        self.config
            .set_value("/backup/s3Endpoint", Value::String(s.s3_endpoint))?;
        self.config
            .set_value("/backup/s3Region", Value::String(s.s3_region))?;
        self.config
            .set_value("/backup/s3Bucket", Value::String(s.s3_bucket))?;
        self.config
            .set_value("/backup/s3Prefix", Value::String(s.s3_prefix))?;
        self.config
            .set_value("/backup/s3AccessKeyId", Value::String(s.s3_access_key_id))?;
        self.config.set_value(
            "/backup/s3ForcePathStyle",
            Value::Bool(s.s3_force_path_style),
        )?;

        Ok(self.get_settings())
    }

    pub fn resolve_runtime_config(&self) -> ResolvedBackupConfig {
        let settings = self.get_settings();
        let webdav_enc: String = self
            .config
            .get_or("/backup/webdavPasswordEnc", String::new());
        let s3_enc: String = self.config.get_or("/backup/s3SecretKeyEnc", String::new());
        let pass_enc: String = self
            .config
            .get_or("/backup/encryptionPassphraseEnc", String::new());

        ResolvedBackupConfig {
            settings,
            webdav_password: dpapi_unprotect_utf8(&webdav_enc).unwrap_or_default(),
            s3_secret_key: dpapi_unprotect_utf8(&s3_enc).unwrap_or_default(),
            encryption_passphrase: dpapi_unprotect_utf8(&pass_enc).unwrap_or_default(),
        }
    }

    fn resolve_transport(&self, resolved: &ResolvedBackupConfig) -> Result<Box<dyn BackupTransport>, String> {
        let override_opt = match self.transport_override.lock() {
            Ok(g) => g.clone(),
            Err(p) => p.into_inner().clone(),
        };
        if let Some(arc_t) = override_opt {
            return Ok(Box::new(ArcTransportWrapper(arc_t)));
        }
        create_backup_transport(resolved)
    }

    pub fn backup_now(&self) -> Result<Value, String> {
        let resolved = self.resolve_runtime_config();
        let transport = self.resolve_transport(&resolved)?;
        let full_cfg = self.config.snapshot();
        let envelope = build_snapshot_envelope(
            &full_cfg,
            &resolved.settings.scope,
            &BTreeMap::new(),
            None,
            None,
            resolved.settings.encryption_enabled,
        );
        let wire = serialize_backup_wire_bytes(
            &envelope,
            resolved.settings.encryption_enabled,
            &resolved.encryption_passphrase,
        )
        .map_err(str::to_string)?;

        let ext = if resolved.settings.encryption_enabled {
            ENCRYPTED_BACKUP_FILE_EXTENSION
        } else {
            BACKUP_FILE_EXTENSION
        };
        let stamp = format_unix_as_amz_date(
            std::time::SystemTime::now()
                .duration_since(std::time::UNIX_EPOCH)
                .map(|d| d.as_secs() as i64)
                .unwrap_or(0),
        );
        let file_name = format!("{BACKUP_FILE_PREFIX}{stamp}{ext}");
        transport.upload_snapshot(&file_name, &wire)?;

        let fp = compute_normalized_config_fingerprint(&full_cfg);
        let _ = self
            .config
            .set_value("/backup/lastSyncedSnapshotId", Value::String(file_name.clone()));
        let _ = self
            .config
            .set_value("/backup/lastSyncedConfigSha256", Value::String(fp));

        Ok(json!({
            "success": true,
            "snapshotName": file_name,
            "bytesTransferred": wire.len(),
            "encrypted": resolved.settings.encryption_enabled,
        }))
    }

    pub fn restore_snapshot(
        &self,
        snapshot_id: &str,
        passphrase_override: &str,
    ) -> Result<Value, String> {
        let resolved = self.resolve_runtime_config();
        let transport = self.resolve_transport(&resolved)?;
        let raw = transport.download_snapshot(snapshot_id)?;
        let effective_pass = if passphrase_override.is_empty() {
            resolved.encryption_passphrase.as_str()
        } else {
            passphrase_override
        };
        let extracted = verify_and_extract_package(&raw, effective_pass).map_err(str::to_string)?;

        let local_full = self.config.snapshot();
        let local_backup = local_full
            .get("backup")
            .cloned()
            .unwrap_or_else(|| json!({}));

        // 恢复前强制生成 pre-restore 保险快照（若已绑定配置文件路径）
        let mut pre_restore_path = String::new();
        let cfg_path_opt = match self.config_file_path.lock() {
            Ok(g) => g.clone(),
            Err(p) => p.into_inner().clone(),
        };
        if let Some(cfg_path) = cfg_path_opt {
            let p = create_pre_restore_snapshot(&cfg_path, &local_full)?;
            pre_restore_path = p.to_string_lossy().to_string();
        }

        let merged = merge_restored_config_json(
            &local_full,
            &extracted.config_json,
            &local_backup,
            &extracted.portable_secrets_json,
            ConfigMergeOptions {
                preserve_machine_local_paths: resolved.settings.scope.preserve_machine_local_paths,
                apply_portable_api_secrets: extracted.summary.encrypted
                    && resolved.settings.scope.include_api_secrets,
            },
        );
        self.config.set_value("/", merged.merged_config)?;

        Ok(json!({
            "success": true,
            "snapshotName": snapshot_id,
            "preRestoreBackupPath": pre_restore_path,
            "restoredApiSecrets": merged.restored_api_secrets,
            "preservedLocalPaths": merged.preserved_local_paths,
        }))
    }
}

struct ArcTransportWrapper(Arc<dyn BackupTransport>);

impl BackupTransport for ArcTransportWrapper {
    fn test_connection(&self) -> Result<String, String> {
        self.0.test_connection()
    }
    fn upload_snapshot(&self, file_name: &str, payload_utf8: &str) -> Result<(), String> {
        self.0.upload_snapshot(file_name, payload_utf8)
    }
    fn list_snapshots(&self) -> Result<Vec<crate::package::BackupSnapshotEntry>, String> {
        self.0.list_snapshots()
    }
    fn download_snapshot(&self, snapshot_id: &str) -> Result<String, String> {
        self.0.download_snapshot(snapshot_id)
    }
    fn delete_snapshot(&self, snapshot_id: &str) -> Result<(), String> {
        self.0.delete_snapshot(snapshot_id)
    }
}

/// OCP `FeatureModule` 实现（默认惰性激活 `LazyOnCommand`）。
pub struct BackupFeatureModule {
    service: Arc<BackupService>,
}

impl BackupFeatureModule {
    pub fn new(service: Arc<BackupService>) -> Self {
        Self { service }
    }

    pub fn service(&self) -> &Arc<BackupService> {
        &self.service
    }
}

impl FeatureModule for BackupFeatureModule {
    fn descriptor(&self) -> ModuleDescriptor {
        ModuleDescriptor {
            id: BACKUP_MODULE_ID.to_string(),
            i18n_namespace: "backup".to_string(),
            fault_domain: FaultDomain::CoreHost,
            activation_policy: ActivationPolicy::LazyOnCommand,
            hotkeys: Vec::new(),
            config_sections: vec![ConfigSectionSpec {
                section_pointer: "/backup".to_string(),
                schema_version: 2,
                defaults: json!({
                    "enabled": false,
                    "provider": "folder",
                    "autoBackupOnExit": false,
                    "keepCount": 10,
                    "encryptionEnabled": false,
                }),
            }],
            compat_dimensions: vec![
                CompatDimension::SafeStorageCloudAndNetworkPath,
                CompatDimension::EnterpriseProxyAndWinHttpCerts,
                CompatDimension::PortableAndAtomicPersistence,
            ],
        }
    }

    fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
        let owner = BACKUP_MODULE_ID;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "backup.getSettings", move |_req| {
            let s = svc.get_settings();
            serde_json::to_value(s).map_err(|e| RpcError::new("SERIALIZE_ERROR", e.to_string()))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "backup.saveSettings", move |req| {
            let saved = svc
                .save_settings_from_json(&req.payload)
                .map_err(|e| RpcError::new("SAVE_SETTINGS_FAILED", e))?;
            serde_json::to_value(saved).map_err(|e| RpcError::new("SERIALIZE_ERROR", e.to_string()))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "backup.testConnection", move |_req| {
            let resolved = svc.resolve_runtime_config();
            let transport = svc
                .resolve_transport(&resolved)
                .map_err(|e| RpcError::new("TRANSPORT_ERROR", e))?;
            let detail = transport
                .test_connection()
                .map_err(|e| RpcError::new("CONNECTION_FAILED", e))?;
            Ok(json!({ "success": true, "detail": detail }))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "backup.backupNow", move |_req| {
            svc.backup_now()
                .map_err(|e| RpcError::new("BACKUP_FAILED", e))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "backup.listSnapshots", move |_req| {
            let resolved = svc.resolve_runtime_config();
            let transport = svc
                .resolve_transport(&resolved)
                .map_err(|e| RpcError::new("TRANSPORT_ERROR", e))?;
            let list = transport
                .list_snapshots()
                .map_err(|e| RpcError::new("LIST_FAILED", e))?;
            Ok(json!({ "success": true, "snapshots": list }))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "backup.inspectRemoteSnapshot", move |req| {
            let snapshot_id = req
                .payload
                .get("snapshotId")
                .and_then(Value::as_str)
                .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing snapshotId"))?;
            let passphrase = req
                .payload
                .get("passphrase")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let resolved = svc.resolve_runtime_config();
            let transport = svc
                .resolve_transport(&resolved)
                .map_err(|e| RpcError::new("TRANSPORT_ERROR", e))?;
            let raw = transport
                .download_snapshot(snapshot_id)
                .map_err(|e| RpcError::new("DOWNLOAD_FAILED", e))?;
            let effective_pass = if passphrase.is_empty() {
                resolved.encryption_passphrase.as_str()
            } else {
                passphrase
            };
            let summary = inspect_package_bytes(&raw, effective_pass)
                .map_err(|e| RpcError::new("INSPECT_FAILED", e))?;
            Ok(json!({ "success": true, "summary": summary }))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "backup.restoreSnapshot", move |req| {
            let snapshot_id = req
                .payload
                .get("snapshotId")
                .and_then(Value::as_str)
                .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing snapshotId"))?;
            let passphrase = req
                .payload
                .get("passphrase")
                .and_then(Value::as_str)
                .unwrap_or_default();
            svc.restore_snapshot(snapshot_id, passphrase)
                .map_err(|e| RpcError::new("RESTORE_FAILED", e))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "backup.exportLocalPackage", move |req| {
            let encrypt = req
                .payload
                .get("encrypt")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let passphrase = req
                .payload
                .get("passphrase")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let full_cfg = svc.config.snapshot();
            let env = build_snapshot_envelope(
                &full_cfg,
                &BackupScope::default(),
                &BTreeMap::new(),
                None,
                None,
                encrypt,
            );
            let wire = serialize_backup_wire_bytes(&env, encrypt, passphrase)
                .map_err(|e| RpcError::new("EXPORT_FAILED", e))?;
            Ok(json!({ "success": true, "packageBytes": wire }))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "backup.checkSyncStatus", move |_req| {
            let resolved = svc.resolve_runtime_config();
            let full_cfg = svc.config.snapshot();
            let local_fp = compute_normalized_config_fingerprint(&full_cfg);
            let has_local_changes = resolved.settings.last_synced_config_sha256.is_empty()
                || local_fp != resolved.settings.last_synced_config_sha256;
            Ok(json!({
                "success": true,
                "localFingerprint": local_fp,
                "localHasUnsyncedChanges": has_local_changes,
            }))
        })?;

        Ok(())
    }

    fn on_activate(&self) -> Result<(), String> {
        t3k_info!("[INFO] t3k-backup 模块已按需惰性激活");
        Ok(())
    }
}
