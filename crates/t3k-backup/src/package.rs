//! `.t3kpack` v2 打包/校验/解包、v1 `.t3kbak` / 裸 `config.json` 向下兼容、`/backup` 凭据剥离、
//! 恢复前强制 `pre-restore` 保险快照与退出自动备份防重/OS 关机跳过策略。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::time::{SystemTime, UNIX_EPOCH};

use serde::{Deserialize, Serialize};
use serde_json::{Map, Value, json};
use t3k_system::atomic_write_str;

use crate::constants::{
    APP_SECRET_DPAPI_PREFIX, BACKUP_FORMAT_V1, BACKUP_FORMAT_V2, BACKUP_MIN_READER_VERSION,
    BACKUP_SCHEMA_VERSION, CONFIG_SCHEMA_VERSION, CURRENT_APP_VERSION,
    DEFAULT_CLIPBOARD_MAX_IMAGE_KB, DEFAULT_CLIPBOARD_MAX_ITEMS,
    DEFAULT_CLIPBOARD_MAX_TOTAL_IMAGE_MB, DEFAULT_KEEP_COUNT, DPAPI_PREFIX,
    LEGACY_BACKUP_SCHEMA_VERSION, LEGACY_CONFIG_JSON_FORMAT, LEGACY_PLAIN_SECRET_FIELDS,
    MACHINE_LOCAL_PATH_FIELDS, MANAGED_API_SECRET_FIELDS, MAX_BACKUP_WIRE_BYTES,
    MAX_CLIPBOARD_MAX_IMAGE_KB, MAX_CLIPBOARD_MAX_ITEMS, MAX_CLIPBOARD_MAX_TOTAL_IMAGE_MB,
    MAX_KEEP_COUNT, MIN_CLIPBOARD_MAX_IMAGE_KB, MIN_CLIPBOARD_MAX_ITEMS,
    MIN_CLIPBOARD_MAX_TOTAL_IMAGE_MB, MIN_KEEP_COUNT, PRE_RESTORE_FILE_PREFIX,
};
use crate::crypto::{
    decrypt_envelope, encrypt_envelope, format_unix_as_amz_date, protect_app_secret_dpapi,
    sha256_hex, unprotect_app_secret_dpapi,
};

/// 云备份传输提供方枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default, Serialize, Deserialize)]
#[serde(rename_all = "lowercase")]
pub enum BackupProviderType {
    None,
    #[default]
    Folder,
    WebDav,
    S3,
}

impl BackupProviderType {
    pub fn as_str(self) -> &'static str {
        match self {
            Self::None => "none",
            Self::Folder => "folder",
            Self::WebDav => "webdav",
            Self::S3 => "s3",
        }
    }

    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "folder" => Self::Folder,
            "webdav" => Self::WebDav,
            "s3" => Self::S3,
            _ => Self::None,
        }
    }
}

/// 统一备份/还原作用域配置。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupScope {
    pub include_settings: bool,
    pub include_gesture_scripts: bool,
    pub include_todo: bool,
    pub include_clipboard: bool,
    pub include_api_secrets: bool,
    pub preserve_machine_local_paths: bool,
    pub clipboard_text: bool,
    pub clipboard_color: bool,
    pub clipboard_image: bool,
    pub clipboard_file: bool,
    pub clipboard_max_image_kb: i32,
    pub clipboard_max_total_image_mb: i32,
    pub clipboard_max_items: i32,
}

impl Default for BackupScope {
    fn default() -> Self {
        Self {
            include_settings: true,
            include_gesture_scripts: true,
            include_todo: true,
            include_clipboard: false,
            include_api_secrets: false,
            preserve_machine_local_paths: true,
            clipboard_text: true,
            clipboard_color: true,
            clipboard_image: false,
            clipboard_file: false,
            clipboard_max_image_kb: DEFAULT_CLIPBOARD_MAX_IMAGE_KB,
            clipboard_max_total_image_mb: DEFAULT_CLIPBOARD_MAX_TOTAL_IMAGE_MB,
            clipboard_max_items: DEFAULT_CLIPBOARD_MAX_ITEMS,
        }
    }
}

impl BackupScope {
    /// 钳位作用域数值边界，防止越界引发 OOM。
    pub fn sanitized(&self) -> Self {
        let mut s = self.clone();
        s.clipboard_max_image_kb = s
            .clipboard_max_image_kb
            .clamp(MIN_CLIPBOARD_MAX_IMAGE_KB, MAX_CLIPBOARD_MAX_IMAGE_KB);
        s.clipboard_max_total_image_mb = s.clipboard_max_total_image_mb.clamp(
            MIN_CLIPBOARD_MAX_TOTAL_IMAGE_MB,
            MAX_CLIPBOARD_MAX_TOTAL_IMAGE_MB,
        );
        s.clipboard_max_items = s
            .clipboard_max_items
            .clamp(MIN_CLIPBOARD_MAX_ITEMS, MAX_CLIPBOARD_MAX_ITEMS);
        s
    }
}

/// 剪贴板备份条目分类统计。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct ClipboardBackupCounts {
    pub text: i32,
    pub color: i32,
    pub image: i32,
    pub file: i32,
    pub skipped_images: i32,
}

/// 备份包内容预览摘要。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupPackageSummary {
    pub format: String,
    pub schema_version: i32,
    pub min_reader_version: i32,
    pub config_schema_version: i32,
    pub encrypted: bool,
    pub requires_passphrase: bool,
    pub app_version: String,
    pub exported_at: String,
    pub machine_name: String,
    pub content_fingerprint: String,
    pub scope: BackupScope,
    pub has_settings: bool,
    pub api_secret_count: i32,
    pub workflow_count: i32,
    pub gesture_script_count: i32,
    pub has_todo: bool,
    pub todo_task_count: i32,
    pub has_clipboard: bool,
    pub clipboard_counts: ClipboardBackupCounts,
}

/// 解包校验通过后的完整备份载荷。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExtractedBackupPackage {
    pub summary: BackupPackageSummary,
    pub config_json: Value,
    pub portable_secrets_json: Value,
    pub custom_scripts_json: BTreeMap<String, String>,
    pub todo_db_json: Value,
    pub clipboard_json: Value,
}

/// 云备份设置快照（永不向前端暴露明文密钥）。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct CloudBackupSettings {
    pub enabled: bool,
    pub provider: BackupProviderType,
    pub auto_backup_on_exit: bool,
    pub keep_count: i32,
    pub encryption_enabled: bool,
    pub scope: BackupScope,
    pub folder_path: String,
    pub webdav_url: String,
    pub webdav_username: String,
    pub has_webdav_password: bool,
    pub s3_endpoint: String,
    pub s3_region: String,
    pub s3_bucket: String,
    pub s3_prefix: String,
    pub s3_access_key_id: String,
    pub s3_force_path_style: bool,
    pub has_s3_secret_key: bool,
    pub has_encryption_passphrase: bool,
    pub last_backup_at_iso: String,
    pub last_backup_status: String,
    pub last_backup_file: String,
    pub last_synced_at_iso: String,
    pub last_synced_snapshot_id: String,
    pub last_synced_config_sha256: String,
}

impl Default for CloudBackupSettings {
    fn default() -> Self {
        Self {
            enabled: false,
            provider: BackupProviderType::Folder,
            auto_backup_on_exit: false,
            keep_count: DEFAULT_KEEP_COUNT,
            encryption_enabled: false,
            scope: BackupScope::default(),
            folder_path: String::new(),
            webdav_url: String::new(),
            webdav_username: String::new(),
            has_webdav_password: false,
            s3_endpoint: String::new(),
            s3_region: "auto".to_string(),
            s3_bucket: String::new(),
            s3_prefix: "tools3000-backups/".to_string(),
            s3_access_key_id: String::new(),
            s3_force_path_style: true,
            has_s3_secret_key: false,
            has_encryption_passphrase: false,
            last_backup_at_iso: String::new(),
            last_backup_status: String::new(),
            last_backup_file: String::new(),
            last_synced_at_iso: String::new(),
            last_synced_snapshot_id: String::new(),
            last_synced_config_sha256: String::new(),
        }
    }
}

/// 内存态解析后的备份运行配置（包含已解密凭据）。
#[derive(Debug, Clone, Default)]
pub struct ResolvedBackupConfig {
    pub settings: CloudBackupSettings,
    pub webdav_password: String,
    pub s3_secret_key: String,
    pub encryption_passphrase: String,
}

/// 远端/本地快照列表条目。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct BackupSnapshotEntry {
    pub id: String,
    pub file_name: String,
    pub size_bytes: u64,
    pub modified_at_iso: String,
    pub encrypted: bool,
}

/// 退出自动备份安全守卫决策枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum AutoBackupExitAction {
    ProceedUpload,
    SkipDisabledOrIncomplete,
    SkipOsShutdown,
    SkipNoLocalChanges,
    SkipRemoteConflict,
    SkipRemoteCheckFailed,
}

/// 退出自动备份评估结果。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct AutoBackupExitEvaluation {
    pub action: AutoBackupExitAction,
    pub reason: String,
    pub remote_latest_snapshot_id: String,
}

/// 配置合并选项。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct ConfigMergeOptions {
    pub preserve_machine_local_paths: bool,
    pub apply_portable_api_secrets: bool,
}

impl Default for ConfigMergeOptions {
    fn default() -> Self {
        Self {
            preserve_machine_local_paths: true,
            apply_portable_api_secrets: false,
        }
    }
}

/// 配置受控深度合并结果。
#[derive(Debug, Clone, PartialEq)]
pub struct ConfigMergeResult {
    pub merged_config: Value,
    pub restored_api_secrets: i32,
    pub preserved_local_paths: i32,
}

fn is_likely_dpapi_token(val: &str) -> bool {
    val.starts_with(APP_SECRET_DPAPI_PREFIX) || val.starts_with(DPAPI_PREFIX)
}

fn is_managed_api_secret_field(section: &str, key: &str) -> bool {
    MANAGED_API_SECRET_FIELDS
        .iter()
        .any(|(s, k, _)| *s == section && *k == key)
        || LEGACY_PLAIN_SECRET_FIELDS
            .iter()
            .any(|(s, k, _)| *s == section && *k == key)
}

fn is_machine_local_path_field(section: &str, key: &str) -> bool {
    MACHINE_LOCAL_PATH_FIELDS
        .iter()
        .any(|(s, k)| *s == section && *k == key)
}

fn is_one_time_migration_sentinel(key: &str, value: &Value) -> bool {
    value.is_boolean() && key.len() > "Migrated".len() && key.ends_with("Migrated")
}

/// 校验 v2+ Additive-Only 备份包版本兼容性。
pub fn is_supported_v2_schema(
    format: &str,
    schema_version: i32,
    min_reader_version: i32,
) -> Result<(), &'static str> {
    if format != BACKUP_FORMAT_V2 {
        return Err("unsupported_backup_format");
    }
    if schema_version < BACKUP_SCHEMA_VERSION {
        return Err("unsupported_backup_schema");
    }
    let effective_min = if min_reader_version > 0 {
        min_reader_version
    } else {
        schema_version
    };
    if effective_min > BACKUP_SCHEMA_VERSION {
        return Err("backup_requires_newer_app");
    }
    Ok(())
}

/// 剥离本机绑定 API 密钥并（仅在端到端加密且显式允许时）提取明文到 `portable_secrets`。
pub fn sanitize_and_extract_api_secrets(
    config: &mut Value,
    allow_extract_plain_secrets: bool,
) -> (i32, Value) {
    let mut portable = Map::new();
    let Some(root) = config.as_object_mut() else {
        return (0, Value::Object(portable));
    };

    let mut extracted_count = 0i32;

    for &(section, key, portable_id) in MANAGED_API_SECRET_FIELDS {
        if let Some(sec_obj) = root.get_mut(section).and_then(Value::as_object_mut)
            && let Some(raw_val) = sec_obj.remove(key).and_then(|v| v.as_str().map(str::to_string))
            && allow_extract_plain_secrets
            && !raw_val.is_empty()
            && let Ok(plain) = unprotect_app_secret_dpapi(&raw_val)
            && !plain.is_empty()
        {
            portable.insert(portable_id.to_string(), Value::String(plain));
            extracted_count += 1;
        }
    }

    for &(section, key, portable_id) in LEGACY_PLAIN_SECRET_FIELDS {
        if let Some(sec_obj) = root.get_mut(section).and_then(Value::as_object_mut)
            && let Some(raw_val) = sec_obj.remove(key).and_then(|v| v.as_str().map(str::to_string))
            && allow_extract_plain_secrets
            && !raw_val.is_empty()
            && !portable.contains_key(portable_id)
            && let Ok(plain) = unprotect_app_secret_dpapi(&raw_val)
            && !plain.is_empty()
        {
            portable.insert(portable_id.to_string(), Value::String(plain));
            extracted_count += 1;
        }
    }

    if let Some(tr_obj) = root.get_mut("translate").and_then(Value::as_object_mut)
        && let Some(profiles) = tr_obj.get_mut("profiles").and_then(Value::as_array_mut)
    {
        for prof in profiles {
            let Some(pobj) = prof.as_object_mut() else {
                continue;
            };
            let prof_id = pobj
                .get("id")
                .and_then(Value::as_str)
                .unwrap_or_default()
                .to_string();
            for (field_key, suffix) in [
                ("apiKeyEnc", ".apiKey"),
                ("apiKey", ".apiKey"),
                ("appIdEnc", ".appId"),
                ("appId", ".appId"),
            ] {
                if let Some(raw_val) = pobj
                    .remove(field_key)
                    .and_then(|v| v.as_str().map(str::to_string))
                    && allow_extract_plain_secrets
                    && !prof_id.is_empty()
                    && !raw_val.is_empty()
                {
                    let portable_id = format!("translate.profile.{prof_id}{suffix}");
                    if !portable.contains_key(&portable_id)
                        && let Ok(plain) = unprotect_app_secret_dpapi(&raw_val)
                        && !plain.is_empty()
                    {
                        portable.insert(portable_id, Value::String(plain));
                        extracted_count += 1;
                    }
                }
            }
        }
    }

    (extracted_count, Value::Object(portable))
}

/// 将任意 JSON 规范化为键升序稳定序列化串，保障指纹与 SHA-256 跨机确定性。
pub fn canonical_json_string(value: &Value) -> String {
    fn sort_value(v: &Value) -> Value {
        match v {
            Value::Object(map) => {
                let mut sorted: BTreeMap<&String, Value> = BTreeMap::new();
                for (k, val) in map {
                    sorted.insert(k, sort_value(val));
                }
                let mut out = Map::new();
                for (k, val) in sorted {
                    out.insert(k.clone(), val);
                }
                Value::Object(out)
            }
            Value::Array(arr) => Value::Array(arr.iter().map(sort_value).collect()),
            other => other.clone(),
        }
    }
    serde_json::to_string(&sort_value(value)).unwrap_or_else(|_| "{}".to_string())
}

/// 计算规范化配置指纹（剔除 `/backup`、`/update`、本机 DPAPI 密文与本机专属绝对路径噪声）。
pub fn compute_normalized_config_fingerprint(full_config_json: &Value) -> String {
    let mut normalized = if full_config_json.is_object() {
        full_config_json.clone()
    } else {
        Value::Object(Map::new())
    };
    if let Some(obj) = normalized.as_object_mut() {
        obj.remove("backup");
        obj.remove("update");
    }
    let _ = sanitize_and_extract_api_secrets(&mut normalized, false);
    if let Some(obj) = normalized.as_object_mut() {
        for &(section, key) in MACHINE_LOCAL_PATH_FIELDS {
            if let Some(sec) = obj.get_mut(section).and_then(Value::as_object_mut) {
                sec.remove(key);
            }
        }
    }
    sha256_hex(canonical_json_string(&normalized).as_bytes())
}

/// 构造 `.t3kpack` v2 快照 JSON（导出时强制剔除 `/backup` 与 `/update` 凭据子树）。
pub fn build_snapshot_envelope(
    full_config_json: &Value,
    scope: &BackupScope,
    custom_scripts: &BTreeMap<String, String>,
    todo_db: Option<&Value>,
    clipboard_payload: Option<&Value>,
    allow_portable_api_secrets: bool,
) -> Value {
    let scope = scope.sanitized();
    let mut payload = Map::new();
    let mut has_settings = false;
    let mut api_secret_count = 0i32;
    let mut workflow_count = 0i32;
    let mut content_fingerprint = String::new();

    if scope.include_settings {
        let mut sanitized = if full_config_json.is_object() {
            full_config_json.clone()
        } else {
            Value::Object(Map::new())
        };
        if let Some(obj) = sanitized.as_object_mut() {
            // 强制剔除 `/backup` 与 `/update` 本机凭据/运行态子树，杜绝云密钥外泄
            obj.remove("backup");
            obj.remove("update");
        }
        content_fingerprint = compute_normalized_config_fingerprint(&sanitized);
        let (cnt, portable_secrets) = sanitize_and_extract_api_secrets(
            &mut sanitized,
            allow_portable_api_secrets && scope.include_api_secrets,
        );
        api_secret_count = cnt;
        if cnt > 0
            && portable_secrets
                .as_object()
                .is_some_and(|m| !m.is_empty())
        {
            payload.insert("portableSecrets".to_string(), portable_secrets);
        }
        workflow_count = count_workflows_in_config(&sanitized);
        payload.insert("config".to_string(), sanitized);
        has_settings = true;
    }

    let mut gesture_script_count = 0i32;
    if scope.include_gesture_scripts {
        let mut scripts_obj = Map::new();
        for (name, body) in custom_scripts {
            if crate::transport::is_safe_backup_file_name(name) {
                scripts_obj.insert(name.clone(), Value::String(body.clone()));
            }
        }
        gesture_script_count = scripts_obj.len() as i32;
        payload.insert(
            "customGestureScripts".to_string(),
            Value::Object(scripts_obj),
        );
    }

    let mut has_todo = false;
    let mut todo_task_count = 0i32;
    if scope.include_todo
        && let Some(todo) = todo_db
        && todo.is_object()
    {
        todo_task_count = todo
            .get("tasks")
            .and_then(Value::as_array)
            .map_or(0, |a| a.len() as i32);
        payload.insert("todo".to_string(), todo.clone());
        has_todo = true;
    }

    let mut has_clipboard = false;
    if scope.include_clipboard
        && let Some(clip) = clipboard_payload
        && clip.is_object()
    {
        payload.insert("clipboard".to_string(), clip.clone());
        has_clipboard = true;
    }

    let payload_val = Value::Object(payload);
    let checksum = sha256_hex(canonical_json_string(&payload_val).as_bytes());
    let exported_at = format_utc_iso_now();

    json!({
        "format": BACKUP_FORMAT_V2,
        "schemaVersion": BACKUP_SCHEMA_VERSION,
        "minReaderVersion": BACKUP_MIN_READER_VERSION,
        "configSchemaVersion": CONFIG_SCHEMA_VERSION,
        "encrypted": false,
        "appVersion": CURRENT_APP_VERSION,
        "exportedAt": exported_at,
        "machineName": std::env::var("COMPUTERNAME").unwrap_or_else(|_| "unknown".to_string()),
        "contentFingerprint": content_fingerprint,
        "scope": scope,
        "summary": {
            "hasSettings": has_settings,
            "apiSecretCount": api_secret_count,
            "workflowCount": workflow_count,
            "gestureScriptCount": gesture_script_count,
            "hasTodo": has_todo,
            "todoTaskCount": todo_task_count,
            "hasClipboard": has_clipboard,
        },
        "sha256": checksum,
        "payload": payload_val,
    })
}

/// 将 `.t3kpack` v2 文档序列化为明文或 AES-256-GCM 零知识密文信封。
pub fn serialize_backup_wire_bytes(
    envelope_doc: &Value,
    encrypt: bool,
    passphrase_utf8: &str,
) -> Result<String, &'static str> {
    let plain = canonical_json_string(envelope_doc);
    if encrypt {
        encrypt_envelope(&plain, passphrase_utf8)
    } else {
        Ok(plain)
    }
}

/// 预览备份包摘要（加密包未提供口令时安全返回 `requires_passphrase = true`）。
pub fn inspect_package_bytes(
    raw_or_encrypted: &str,
    passphrase_utf8: &str,
) -> Result<BackupPackageSummary, &'static str> {
    if raw_or_encrypted.is_empty() || raw_or_encrypted.len() > MAX_BACKUP_WIRE_BYTES {
        return Err(if raw_or_encrypted.is_empty() {
            "invalid_backup_json"
        } else {
            "payload_too_large"
        });
    }
    let outer: Value = serde_json::from_str(raw_or_encrypted).map_err(|_| "invalid_backup_json")?;
    let Some(obj) = outer.as_object() else {
        return Err("invalid_backup_root");
    };
    let is_enc = obj
        .get("encrypted")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    if is_enc && passphrase_utf8.is_empty() {
        return Ok(BackupPackageSummary {
            format: obj
                .get("format")
                .and_then(Value::as_str)
                .unwrap_or(BACKUP_FORMAT_V2)
                .to_string(),
            schema_version: obj
                .get("schemaVersion")
                .and_then(Value::as_i64)
                .unwrap_or(i64::from(BACKUP_SCHEMA_VERSION)) as i32,
            encrypted: true,
            requires_passphrase: true,
            ..Default::default()
        });
    }
    let extracted = verify_and_extract_package(raw_or_encrypted, passphrase_utf8)?;
    Ok(extracted.summary)
}

/// 统一校验并提取完整备份包（无缝兼容 v2 `.t3kpack` / v1 `.t3kbak` / 旧版裸 `config.json`）。
pub fn verify_and_extract_package(
    raw_or_encrypted: &str,
    passphrase_utf8: &str,
) -> Result<ExtractedBackupPackage, &'static str> {
    if raw_or_encrypted.is_empty() || raw_or_encrypted.len() > MAX_BACKUP_WIRE_BYTES {
        return Err(if raw_or_encrypted.is_empty() {
            "invalid_backup_json"
        } else {
            "payload_too_large"
        });
    }

    let outer: Value = serde_json::from_str(raw_or_encrypted).map_err(|_| "invalid_backup_json")?;
    if !outer.is_object() {
        return Err("invalid_backup_root");
    }

    let was_encrypted = outer
        .get("encrypted")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let plain_doc: Value = if was_encrypted {
        let plain_text = decrypt_envelope(raw_or_encrypted, passphrase_utf8)?;
        serde_json::from_str(&plain_text).map_err(|_| "invalid_decrypted_payload")?
    } else {
        outer
    };

    let Some(obj) = plain_doc.as_object() else {
        return Err("invalid_backup_root");
    };

    let format = obj
        .get("format")
        .and_then(Value::as_str)
        .unwrap_or_default();
    let schema_ver = obj
        .get("schemaVersion")
        .and_then(Value::as_i64)
        .unwrap_or(0) as i32;
    let min_reader_ver = obj
        .get("minReaderVersion")
        .and_then(Value::as_i64)
        .map_or(schema_ver, |v| v as i32);

    // 1. v2 `.t3kpack` / `.enc.t3kpack`
    if format == BACKUP_FORMAT_V2 {
        is_supported_v2_schema(format, schema_ver, min_reader_ver)?;
        let Some(payload) = obj.get("payload").filter(|v| v.is_object()) else {
            return Err("unsupported_backup_schema");
        };
        let expected_sha = obj
            .get("sha256")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let actual_canonical = sha256_hex(canonical_json_string(payload).as_bytes());
        let actual_raw = sha256_hex(
            serde_json::to_string(payload)
                .unwrap_or_default()
                .as_bytes(),
        );
        if expected_sha.is_empty()
            || (expected_sha != actual_canonical && expected_sha != actual_raw)
        {
            return Err("checksum_mismatch");
        }

        let mut pkg = ExtractedBackupPackage::default();
        pkg.summary.format = BACKUP_FORMAT_V2.to_string();
        pkg.summary.schema_version = schema_ver;
        pkg.summary.min_reader_version = min_reader_ver;
        pkg.summary.config_schema_version = obj
            .get("configSchemaVersion")
            .and_then(Value::as_i64)
            .unwrap_or(i64::from(CONFIG_SCHEMA_VERSION))
            as i32;
        pkg.summary.encrypted = was_encrypted;
        pkg.summary.app_version = obj
            .get("appVersion")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        pkg.summary.exported_at = obj
            .get("exportedAt")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        pkg.summary.machine_name = obj
            .get("machineName")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        pkg.summary.content_fingerprint = obj
            .get("contentFingerprint")
            .and_then(Value::as_str)
            .unwrap_or_default()
            .to_string();
        if let Some(scope_val) = obj.get("scope")
            && let Ok(parsed_scope) = serde_json::from_value::<BackupScope>(scope_val.clone())
        {
            pkg.summary.scope = parsed_scope.sanitized();
        }

        if let Some(cfg) = payload.get("config").filter(|v| v.is_object()) {
            let mut clean_cfg = cfg.clone();
            if let Some(map) = clean_cfg.as_object_mut() {
                map.remove("backup");
            }
            pkg.summary.has_settings = true;
            pkg.summary.workflow_count = count_workflows_in_config(&clean_cfg);
            if pkg.summary.content_fingerprint.is_empty() {
                pkg.summary.content_fingerprint =
                    compute_normalized_config_fingerprint(&clean_cfg);
            }
            pkg.config_json = clean_cfg;
        }
        if let Some(ps) = payload.get("portableSecrets").filter(|v| v.is_object()) {
            pkg.summary.api_secret_count = ps.as_object().map_or(0, |m| m.len() as i32);
            pkg.portable_secrets_json = ps.clone();
        }
        if let Some(scripts) = payload
            .get("customGestureScripts")
            .and_then(Value::as_object)
        {
            for (k, v) in scripts {
                if let Some(s) = v.as_str() {
                    pkg.custom_scripts_json.insert(k.clone(), s.to_string());
                }
            }
            pkg.summary.gesture_script_count = pkg.custom_scripts_json.len() as i32;
        }
        if let Some(todo) = payload.get("todo").filter(|v| v.is_object()) {
            pkg.summary.has_todo = true;
            pkg.summary.todo_task_count = todo
                .get("tasks")
                .and_then(Value::as_array)
                .map_or(0, |a| a.len() as i32);
            pkg.todo_db_json = todo.clone();
        }
        if let Some(clip) = payload.get("clipboard").filter(|v| v.is_object()) {
            pkg.summary.has_clipboard = true;
            pkg.clipboard_json = clip.clone();
        }
        return Ok(pkg);
    }

    // 2. 向后兼容 v1 `.t3kbak` / `.enc.t3kbak`
    if format == BACKUP_FORMAT_V1 && schema_ver == LEGACY_BACKUP_SCHEMA_VERSION {
        let Some(payload) = obj.get("payload").filter(|v| v.is_object()) else {
            return Err("unsupported_backup_schema");
        };
        let expected_sha = obj
            .get("sha256")
            .and_then(Value::as_str)
            .unwrap_or_default();
        let actual_canonical = sha256_hex(canonical_json_string(payload).as_bytes());
        let actual_raw = sha256_hex(
            serde_json::to_string(payload)
                .unwrap_or_default()
                .as_bytes(),
        );
        if expected_sha.is_empty()
            || (expected_sha != actual_canonical && expected_sha != actual_raw)
        {
            return Err("checksum_mismatch");
        }
        let Some(cfg) = payload.get("config").filter(|v| v.is_object()) else {
            return Err("missing_config_payload");
        };
        let mut clean_cfg = cfg.clone();
        if let Some(map) = clean_cfg.as_object_mut() {
            map.remove("backup");
        }
        let mut pkg = ExtractedBackupPackage {
            config_json: clean_cfg,
            ..Default::default()
        };
        if let Some(scripts) = payload
            .get("customGestureScripts")
            .and_then(Value::as_object)
        {
            for (k, v) in scripts {
                if let Some(s) = v.as_str() {
                    pkg.custom_scripts_json.insert(k.clone(), s.to_string());
                }
            }
        }
        pkg.summary.format = BACKUP_FORMAT_V1.to_string();
        pkg.summary.schema_version = LEGACY_BACKUP_SCHEMA_VERSION;
        pkg.summary.encrypted = was_encrypted;
        pkg.summary.has_settings = true;
        pkg.summary.workflow_count = count_workflows_in_config(&pkg.config_json);
        pkg.summary.gesture_script_count = pkg.custom_scripts_json.len() as i32;
        pkg.summary.content_fingerprint =
            compute_normalized_config_fingerprint(&pkg.config_json);
        return Ok(pkg);
    }

    // 3. 向后兼容旧版裸 `config.json`
    if format.is_empty() && looks_like_legacy_config_json(&plain_doc) {
        let mut clean_cfg = plain_doc;
        if let Some(map) = clean_cfg.as_object_mut() {
            map.remove("backup");
        }
        let mut pkg = ExtractedBackupPackage::default();
        pkg.summary.format = LEGACY_CONFIG_JSON_FORMAT.to_string();
        pkg.summary.schema_version = 0;
        pkg.summary.encrypted = was_encrypted;
        pkg.summary.has_settings = true;
        pkg.summary.workflow_count = count_workflows_in_config(&clean_cfg);
        pkg.summary.content_fingerprint = compute_normalized_config_fingerprint(&clean_cfg);
        pkg.config_json = clean_cfg;
        return Ok(pkg);
    }

    Err("unsupported_backup_schema")
}

/// 受控深度合并恢复配置：永远保护本机 `/backup`、`/update` 与本机密钥/路径，自动复位缺失的 `*Migrated` 哨兵。
pub fn merge_restored_config_json(
    local_config: &Value,
    restored_config: &Value,
    current_local_backup_subtree: &Value,
    portable_secrets: &Value,
    options: ConfigMergeOptions,
) -> ConfigMergeResult {
    let mut base = if local_config.is_object() {
        local_config.clone()
    } else {
        Value::Object(Map::new())
    };
    let incoming = if restored_config.is_object() {
        restored_config.clone()
    } else {
        Value::Object(Map::new())
    };

    let mut preserved_paths = 0i32;
    deep_merge_config_object(
        &mut base,
        &incoming,
        "",
        0,
        options.preserve_machine_local_paths,
        &mut preserved_paths,
    );

    let mut restored_api_secrets = 0i32;
    if options.apply_portable_api_secrets
        && let Some(ps_map) = portable_secrets.as_object()
    {
        for &(section, key, portable_id) in MANAGED_API_SECRET_FIELDS {
            if let Some(plain) = ps_map.get(portable_id).and_then(Value::as_str)
                && !plain.trim().is_empty()
                && let Ok(reencrypted) = protect_app_secret_dpapi(plain.trim())
                && !reencrypted.is_empty()
            {
                let root = base.as_object_mut().expect("base is object");
                let sec = root
                    .entry(section.to_string())
                    .or_insert_with(|| Value::Object(Map::new()));
                if !sec.is_object() {
                    *sec = Value::Object(Map::new());
                }
                sec.as_object_mut()
                    .expect("section is object")
                    .insert(key.to_string(), Value::String(reencrypted));
                restored_api_secrets += 1;
            }
        }
    }

    // 永远恢复并保护本机 `/backup` 凭据子树
    if let Some(root) = base.as_object_mut() {
        root.remove("backup");
        if current_local_backup_subtree
            .as_object()
            .is_some_and(|m| !m.is_empty())
        {
            root.insert("backup".to_string(), current_local_backup_subtree.clone());
        }
    }

    ConfigMergeResult {
        merged_config: base,
        restored_api_secrets,
        preserved_local_paths: preserved_paths,
    }
}

fn deep_merge_config_object(
    target: &mut Value,
    incoming: &Value,
    top_section: &str,
    depth: usize,
    preserve_local_paths: bool,
    preserved_paths: &mut i32,
) {
    if depth > 12 {
        return;
    }
    let (Some(t_map), Some(i_map)) = (target.as_object_mut(), incoming.as_object()) else {
        return;
    };

    if depth >= 1 {
        for (k, v) in t_map.iter_mut() {
            if is_one_time_migration_sentinel(k, v) && v.as_bool() == Some(true) && !i_map.contains_key(k) {
                *v = Value::Bool(false);
            }
        }
    }

    for (key, val) in i_map {
        if depth == 0 && (key == "backup" || key == "update") {
            continue;
        }
        let sec = if depth == 0 { key.as_str() } else { top_section };

        if depth == 1 && is_managed_api_secret_field(sec, key) {
            if !t_map.contains_key(key)
                && let Some(raw) = val.as_str()
                && !raw.is_empty()
                && !is_likely_dpapi_token(raw)
                && let Ok(enc) = protect_app_secret_dpapi(raw)
            {
                t_map.insert(key.clone(), Value::String(enc));
            }
            continue;
        }

        if depth == 1
            && preserve_local_paths
            && is_machine_local_path_field(sec, key)
            && t_map
                .get(key)
                .and_then(Value::as_str)
                .is_some_and(|s| !s.is_empty())
        {
            *preserved_paths += 1;
            continue;
        }

        if val.is_object() && t_map.get(key).is_some_and(Value::is_object) {
            if let Some(child) = t_map.get_mut(key) {
                deep_merge_config_object(
                    child,
                    val,
                    sec,
                    depth + 1,
                    preserve_local_paths,
                    preserved_paths,
                );
            }
        } else {
            t_map.insert(key.clone(), val.clone());
        }
    }
}

/// 恢复配置前强制在同目录落盘 `config.pre-restore-<timestamp>.json` 保险快照（防误覆盖不可逆丢失）。
pub fn create_pre_restore_snapshot(
    target_config_file: &Path,
    current_config_json: &Value,
) -> Result<PathBuf, String> {
    let parent = target_config_file
        .parent()
        .filter(|p| !p.as_os_str().is_empty())
        .ok_or_else(|| "invalid_config_parent_dir".to_string())?;
    fs::create_dir_all(parent).map_err(|e| format!("create_dir_failed: {e}"))?;

    let stamp = format_unix_as_amz_date(unix_now());
    let file_name = format!("{PRE_RESTORE_FILE_PREFIX}{stamp}.json");
    let backup_path = parent.join(file_name);
    let content = serde_json::to_string_pretty(current_config_json)
        .map_err(|e| format!("serialize_pre_restore_failed: {e}"))?;
    atomic_write_str(&backup_path, &content)
        .map_err(|e| format!("write_pre_restore_failed: {e}"))?;
    Ok(backup_path)
}

/// 退出自动备份安全守卫评估（含 OS 关机强制跳过、防重配置指纹比对与远端冲突守卫）。
pub fn evaluate_auto_backup_on_exit(
    resolved: &ResolvedBackupConfig,
    full_config_json: &Value,
    is_os_shutdown: bool,
    remote_latest_snapshot_id: Option<&str>,
    remote_check_failed: Option<&str>,
) -> AutoBackupExitEvaluation {
    // 1. OS 关机/注销快车道强制跳过云备份（守护 <300ms 零卡死关机 SLA）
    if is_os_shutdown {
        return AutoBackupExitEvaluation {
            action: AutoBackupExitAction::SkipOsShutdown,
            reason: "os_shutdown_fast_exit".to_string(),
            remote_latest_snapshot_id: String::new(),
        };
    }

    let s = &resolved.settings;
    if !s.enabled || !s.auto_backup_on_exit {
        return AutoBackupExitEvaluation {
            action: AutoBackupExitAction::SkipDisabledOrIncomplete,
            reason: "disabled".to_string(),
            remote_latest_snapshot_id: String::new(),
        };
    }

    match s.provider {
        BackupProviderType::None => {
            return AutoBackupExitEvaluation {
                action: AutoBackupExitAction::SkipDisabledOrIncomplete,
                reason: "provider_none".to_string(),
                remote_latest_snapshot_id: String::new(),
            };
        }
        BackupProviderType::Folder if s.folder_path.trim().is_empty() => {
            return AutoBackupExitEvaluation {
                action: AutoBackupExitAction::SkipDisabledOrIncomplete,
                reason: "missing_folder_path".to_string(),
                remote_latest_snapshot_id: String::new(),
            };
        }
        BackupProviderType::WebDav if s.webdav_url.trim().is_empty() => {
            return AutoBackupExitEvaluation {
                action: AutoBackupExitAction::SkipDisabledOrIncomplete,
                reason: "missing_webdav_url".to_string(),
                remote_latest_snapshot_id: String::new(),
            };
        }
        BackupProviderType::S3
            if s.s3_endpoint.trim().is_empty()
                || s.s3_bucket.trim().is_empty()
                || s.s3_access_key_id.trim().is_empty()
                || resolved.s3_secret_key.is_empty() =>
        {
            return AutoBackupExitEvaluation {
                action: AutoBackupExitAction::SkipDisabledOrIncomplete,
                reason: "incomplete_s3_config".to_string(),
                remote_latest_snapshot_id: String::new(),
            };
        }
        _ => {}
    }

    // 2. 本地防重指纹校验
    if !s.last_synced_config_sha256.is_empty() {
        let local_fp = compute_normalized_config_fingerprint(full_config_json);
        if local_fp == s.last_synced_config_sha256 {
            return AutoBackupExitEvaluation {
                action: AutoBackupExitAction::SkipNoLocalChanges,
                reason: "no_local_changes".to_string(),
                remote_latest_snapshot_id: String::new(),
            };
        }
    }

    // 3. 远端防冲突守卫
    if let Some(err) = remote_check_failed {
        return AutoBackupExitEvaluation {
            action: AutoBackupExitAction::SkipRemoteCheckFailed,
            reason: err.to_string(),
            remote_latest_snapshot_id: String::new(),
        };
    }
    if let Some(latest_id) = remote_latest_snapshot_id
        && !latest_id.is_empty()
    {
        if s.last_synced_snapshot_id.is_empty() {
            return AutoBackupExitEvaluation {
                action: AutoBackupExitAction::SkipRemoteConflict,
                reason: "unlinked_remote_snapshots".to_string(),
                remote_latest_snapshot_id: latest_id.to_string(),
            };
        }
        if latest_id != s.last_synced_snapshot_id {
            return AutoBackupExitEvaluation {
                action: AutoBackupExitAction::SkipRemoteConflict,
                reason: "remote_has_newer_snapshot".to_string(),
                remote_latest_snapshot_id: latest_id.to_string(),
            };
        }
    }

    AutoBackupExitEvaluation {
        action: AutoBackupExitAction::ProceedUpload,
        reason: "ready".to_string(),
        remote_latest_snapshot_id: remote_latest_snapshot_id.unwrap_or_default().to_string(),
    }
}

/// 钳位快照保留份数。
pub fn clamp_keep_count(raw: i32) -> i32 {
    raw.clamp(MIN_KEEP_COUNT, MAX_KEEP_COUNT)
}

fn count_workflows_in_config(cfg: &Value) -> i32 {
    cfg.pointer("/workflows/items")
        .and_then(Value::as_array)
        .map_or(0, |a| a.len() as i32)
}

fn looks_like_legacy_config_json(doc: &Value) -> bool {
    let Some(obj) = doc.as_object() else {
        return false;
    };
    [
        "general",
        "hotkeys",
        "gesture",
        "search",
        "capture",
        "clipboard",
        "translate",
        "workflows",
    ]
    .iter()
    .any(|k| obj.contains_key(*k))
}

fn unix_now() -> i64 {
    SystemTime::now()
        .duration_since(UNIX_EPOCH)
        .map(|d| d.as_secs() as i64)
        .unwrap_or(0)
}

fn format_utc_iso_now() -> String {
    let amz = format_unix_as_amz_date(unix_now());
    if amz.len() >= 15 {
        format!(
            "{}-{}-{}T{}:{}:{}Z",
            &amz[0..4],
            &amz[4..6],
            &amz[6..8],
            &amz[9..11],
            &amz[11..13],
            &amz[13..15]
        )
    } else {
        "1970-01-01T00:00:00Z".to_string()
    }
}
