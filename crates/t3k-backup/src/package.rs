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

/// 自动探测到的本机云同步盘候选目录（供 `backup.getSettings` 返回 `detectedFolders`）。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct DetectedSyncFolder {
    pub id: String,
    pub label: String,
    pub path: String,
}

/// 解包校验通过后的完整备份载荷。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct ExtractedBackupPackage {
    pub summary: BackupPackageSummary,
    pub config_json: Value,
    pub portable_secrets_json: Value,
    pub text_expander_rules_json: Value,
    pub translate_history_json: Value,
    pub translate_vocab_json: Value,
    pub custom_scripts_json: BTreeMap<String, String>,
    pub todo_db_json: Value,
    pub clipboard_json: Value,
}

/// 打包时的附加配置域 JSON 附属文件（`text_expander_rules.json`、`translate/history.json`、`translate/vocab.json`）。
#[derive(Debug, Clone, Default)]
pub struct BackupExtraSidecars<'a> {
    pub text_expander_rules: Option<&'a Value>,
    pub translate_history: Option<&'a Value>,
    pub translate_vocab: Option<&'a Value>,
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
    build_snapshot_envelope_with_sidecars(
        full_config_json,
        scope,
        custom_scripts,
        todo_db,
        clipboard_payload,
        &BackupExtraSidecars::default(),
        allow_portable_api_secrets,
    )
}

/// 构造 `.t3kpack` v2 完整快照 JSON（包含 `textExpanderRules` / `translateHistory` / `translateVocab`，与 v1.7.25 100% 互通）。
pub fn build_snapshot_envelope_with_sidecars(
    full_config_json: &Value,
    scope: &BackupScope,
    custom_scripts: &BTreeMap<String, String>,
    todo_db: Option<&Value>,
    clipboard_payload: Option<&Value>,
    extra_sidecars: &BackupExtraSidecars<'_>,
    allow_portable_api_secrets: bool,
) -> Value {
    let scope = scope.sanitized();
    let mut payload = Map::new();
    let mut has_settings = false;
    let mut api_secret_count = 0i32;
    let mut workflow_count = 0i32;
    let mut text_expander_rule_count = 0i32;
    let mut translate_history_count = 0i32;
    let mut translate_vocab_count = 0i32;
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

        if let Some(te) = extra_sidecars.text_expander_rules
            && !te.is_null()
        {
            text_expander_rule_count = te
                .get("rules")
                .and_then(Value::as_array)
                .or_else(|| te.as_array())
                .map_or(0, |a| a.len() as i32);
            payload.insert("textExpanderRules".to_string(), te.clone());
        }
        if let Some(hist) = extra_sidecars.translate_history
            && !hist.is_null()
        {
            translate_history_count = hist
                .get("items")
                .and_then(Value::as_array)
                .or_else(|| hist.as_array())
                .map_or(0, |a| a.len() as i32);
            payload.insert("translateHistory".to_string(), hist.clone());
        }
        if let Some(vocab) = extra_sidecars.translate_vocab
            && !vocab.is_null()
        {
            translate_vocab_count = vocab
                .get("items")
                .and_then(Value::as_array)
                .or_else(|| vocab.as_array())
                .map_or(0, |a| a.len() as i32);
            payload.insert("translateVocab".to_string(), vocab.clone());
        }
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
            "textExpanderRuleCount": text_expander_rule_count,
            "translateHistoryCount": translate_history_count,
            "translateVocabCount": translate_vocab_count,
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
        if let Some(te) = payload.get("textExpanderRules").filter(|v| !v.is_null()) {
            pkg.text_expander_rules_json = te.clone();
        }
        if let Some(th) = payload.get("translateHistory").filter(|v| !v.is_null()) {
            pkg.translate_history_json = th.clone();
        }
        if let Some(tv) = payload.get("translateVocab").filter(|v| !v.is_null()) {
            pkg.translate_vocab_json = tv.clone();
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

/// 平滑迁移历史版本配置 Schema（对齐 `main:BackupMergeCompat.cpp:491-506`）。
pub fn migrate_restored_config_schema(in_out_config: &mut Value) {
    let Some(root) = in_out_config.as_object_mut() else {
        return;
    };
    if let Some(clip) = root.get_mut("clipboard").and_then(Value::as_object_mut)
        && !clip.contains_key("splitPaneWidthDip")
        && let Some(w) = clip.get("popupWidthDip").and_then(Value::as_i64)
        && (540..=1600).contains(&w)
    {
        clip.insert("splitPaneWidthDip".to_string(), Value::from(w));
    }
}

/// 受控深度合并恢复配置：永远保护本机 `/backup`、`/update`、`/translate/profiles` 槽位凭据与本机路径，
/// 恢复 `translate.profile.<id>.{apiKey,appId}` 并执行 schema 迁移与 `*Migrated` 哨兵复位。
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
    let mut incoming = if restored_config.is_object() {
        restored_config.clone()
    } else {
        Value::Object(Map::new())
    };
    migrate_restored_config_schema(&mut incoming);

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

        // 恢复多服务翻译槽位可移植密钥 (`translate.profile.<id>.apiKey` / `.appId`)
        if let Some(profiles) = base
            .get_mut("translate")
            .and_then(Value::as_object_mut)
            .and_then(|t| t.get_mut("profiles"))
            .and_then(Value::as_array_mut)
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
                if prof_id.is_empty() {
                    continue;
                }
                for (suffix, enc_key) in [(".apiKey", "apiKeyEnc"), (".appId", "appIdEnc")] {
                    let portable_id = format!("translate.profile.{prof_id}{suffix}");
                    if let Some(plain) = ps_map.get(&portable_id).and_then(Value::as_str)
                        && !plain.trim().is_empty()
                        && let Ok(reencrypted) = protect_app_secret_dpapi(plain.trim())
                        && !reencrypted.is_empty()
                    {
                        pobj.insert(enc_key.to_string(), Value::String(reencrypted));
                        restored_api_secrets += 1;
                    }
                }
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

        // 保护本机多服务翻译槽位凭据：合并 /translate/profiles 按 id+kind 保留目标机 apiKeyEnc/appIdEnc
        if depth == 1 && sec == "translate" && key == "profiles" && val.is_array() {
            let prev_profiles = t_map
                .get(key)
                .and_then(Value::as_array)
                .cloned()
                .unwrap_or_default();
            let mut merged_profiles = Vec::new();
            for item in val.as_array().expect("checked is_array") {
                let Some(item_obj) = item.as_object() else {
                    continue;
                };
                let mut next_obj = item_obj.clone();
                let item_id = next_obj
                    .get("id")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let item_kind = next_obj
                    .get("kind")
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .to_string();
                let prev_match = prev_profiles.iter().find_map(|p| {
                    let po = p.as_object()?;
                    let pid = po.get("id").and_then(Value::as_str).unwrap_or_default();
                    let pkind = po.get("kind").and_then(Value::as_str).unwrap_or_default();
                    (pid == item_id && pkind == item_kind).then_some(po)
                });

                for (enc_key, plain_key) in [("apiKeyEnc", "apiKey"), ("appIdEnc", "appId")] {
                    let mut imported_plain = String::new();
                    if let Some(cand) = next_obj
                        .remove(plain_key)
                        .and_then(|v| v.as_str().map(str::to_string))
                        && !cand.is_empty()
                        && !is_likely_dpapi_token(&cand)
                    {
                        imported_plain = cand;
                    }
                    if let Some(enc_cand) = next_obj
                        .remove(enc_key)
                        .and_then(|v| v.as_str().map(str::to_string))
                        && imported_plain.is_empty()
                        && !enc_cand.is_empty()
                        && !is_likely_dpapi_token(&enc_cand)
                    {
                        imported_plain = enc_cand;
                    }

                    if let Some(prev_val) = prev_match
                        .and_then(|pm| pm.get(enc_key))
                        .and_then(Value::as_str)
                        .filter(|s| !s.is_empty())
                    {
                        next_obj.insert(enc_key.to_string(), Value::String(prev_val.to_string()));
                    } else if !imported_plain.is_empty()
                        && let Ok(enc) = protect_app_secret_dpapi(&imported_plain)
                        && !enc.is_empty()
                    {
                        next_obj.insert(enc_key.to_string(), Value::String(enc));
                    }
                }
                merged_profiles.push(Value::Object(next_obj));
            }
            t_map.insert(key.clone(), Value::Array(merged_profiles));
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

/// 归一化 To Do 数据库结构并 1:1 重放合并 `todo.wal.jsonl` 全部 9 类事务操作（零 WAL 丢失）。
pub fn compact_todo_database_with_wal(base_db: Option<&Value>, wal_text: &str) -> Value {
    fn normalize_todo_db(raw: Option<&Value>) -> Value {
        let mut db = json!({
            "schema_version": 2,
            "groups": [],
            "lists": [],
            "tasks": [],
            "view_prefs": {},
        });
        let Some(obj) = raw.and_then(Value::as_object) else {
            return db;
        };
        if let Some(sv) = obj.get("schema_version").and_then(Value::as_i64)
            && sv >= 1
        {
            db["schema_version"] = Value::from(sv);
        }
        if let Some(arr) = obj.get("groups").and_then(Value::as_array) {
            db["groups"] = Value::Array(arr.clone());
        }
        if let Some(arr) = obj.get("lists").and_then(Value::as_array) {
            db["lists"] = Value::Array(arr.clone());
        }
        if let Some(arr) = obj.get("tasks").and_then(Value::as_array) {
            db["tasks"] = Value::Array(arr.clone());
        }
        if let Some(vp) = obj.get("view_prefs").and_then(Value::as_object) {
            db["view_prefs"] = Value::Object(vp.clone());
        }
        db
    }

    fn upsert_by_id(arr: &mut Value, item: &Value) {
        let Some(list) = arr.as_array_mut() else {
            return;
        };
        let id = item
            .get("id")
            .and_then(Value::as_str)
            .unwrap_or_default();
        if id.is_empty() {
            return;
        }
        if let Some(slot) = list
            .iter_mut()
            .find(|e| e.get("id").and_then(Value::as_str) == Some(id))
        {
            *slot = item.clone();
        } else {
            list.push(item.clone());
        }
    }

    fn erase_by_id(arr: &mut Value, target_id: &str) {
        if let Some(list) = arr.as_array_mut() {
            list.retain(|e| e.get("id").and_then(Value::as_str) != Some(target_id));
        }
    }

    let mut db = normalize_todo_db(base_db);
    for line in wal_text.lines() {
        let trimmed = line.trim();
        if trimmed.is_empty() {
            continue;
        }
        let Ok(rec) = serde_json::from_str::<Value>(trimmed) else {
            continue;
        };
        let Some(op) = rec.get("op").and_then(Value::as_str) else {
            continue;
        };
        match op {
            "upsert_group" => {
                if let Some(g) = rec.get("group").filter(|v| v.is_object()) {
                    upsert_by_id(&mut db["groups"], g);
                }
            }
            "delete_group" => {
                let gid = rec
                    .get("group_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !gid.is_empty() {
                    erase_by_id(&mut db["groups"], gid);
                    if let Some(lists) = db["lists"].as_array_mut() {
                        for l in lists {
                            if l.get("group_id").and_then(Value::as_str) == Some(gid)
                                && let Some(lo) = l.as_object_mut()
                            {
                                lo.insert("group_id".to_string(), Value::String(String::new()));
                            }
                        }
                    }
                }
            }
            "upsert_list" => {
                if let Some(l) = rec.get("list").filter(|v| v.is_object()) {
                    upsert_by_id(&mut db["lists"], l);
                }
            }
            "delete_list" => {
                let lid = rec
                    .get("list_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !lid.is_empty() {
                    erase_by_id(&mut db["lists"], lid);
                    if let Some(tasks) = db["tasks"].as_array_mut() {
                        for t in tasks {
                            if t.get("list_id").and_then(Value::as_str) == Some(lid)
                                && let Some(to) = t.as_object_mut()
                            {
                                to.insert("list_id".to_string(), Value::String("tasks".to_string()));
                            }
                        }
                    }
                }
            }
            "delete_list_with_tasks" => {
                let lid = rec
                    .get("list_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                let delete_tasks = rec
                    .get("delete_tasks")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                if !lid.is_empty() {
                    erase_by_id(&mut db["lists"], lid);
                    if let Some(tasks) = db["tasks"].as_array_mut() {
                        if delete_tasks {
                            tasks.retain(|t| t.get("list_id").and_then(Value::as_str) != Some(lid));
                        } else {
                            for t in tasks {
                                if t.get("list_id").and_then(Value::as_str) == Some(lid)
                                    && let Some(to) = t.as_object_mut()
                                {
                                    to.insert(
                                        "list_id".to_string(),
                                        Value::String("tasks".to_string()),
                                    );
                                }
                            }
                        }
                    }
                }
            }
            "upsert_task" => {
                if let Some(t) = rec.get("task").filter(|v| v.is_object()) {
                    upsert_by_id(&mut db["tasks"], t);
                }
            }
            "delete_task" => {
                let tid = rec
                    .get("task_id")
                    .and_then(Value::as_str)
                    .unwrap_or_default();
                if !tid.is_empty() {
                    erase_by_id(&mut db["tasks"], tid);
                }
            }
            "set_view_prefs" => {
                if let Some(vp) = rec.get("view_prefs").filter(|v| v.is_object()) {
                    db["view_prefs"] = vp.clone();
                }
            }
            "replace_all" => {
                if let Some(new_db) = rec.get("db").filter(|v| v.is_object()) {
                    db = normalize_todo_db(Some(new_db));
                }
            }
            _ => {}
        }
    }
    db
}

fn detect_local_sync_folders_with_probe<FDir, FDrive>(
    user_profile: &str,
    local_app_data: &str,
    onedrive_vars: &[&str],
    dir_exists: FDir,
    mut probe_drive_my_drive: FDrive,
) -> Vec<DetectedSyncFolder>
where
    FDir: Fn(&Path) -> bool,
    FDrive: FnMut(char) -> Option<PathBuf>,
{
    use std::collections::HashSet;

    let mut out = Vec::new();
    let mut seen = HashSet::new();
    let mut try_add = |id: &str, label: &str, base: PathBuf| {
        if base.as_os_str().is_empty() || !dir_exists(&base) {
            return;
        }
        let target = base.join("Tools3000Backups");
        let path_str = target.to_string_lossy().into_owned();
        if seen.insert(path_str.to_ascii_lowercase()) {
            out.push(DetectedSyncFolder {
                id: id.to_string(),
                label: label.to_string(),
                path: path_str,
            });
        }
    };

    for v in onedrive_vars {
        if !v.trim().is_empty() {
            try_add("onedrive", "Microsoft OneDrive", PathBuf::from(v.trim()));
        }
    }
    if !user_profile.trim().is_empty() {
        let home = PathBuf::from(user_profile.trim());
        try_add("onedrive", "Microsoft OneDrive", home.join("OneDrive"));
        try_add("google-drive", "Google Drive", home.join("Google Drive"));
        try_add("google-drive", "Google Drive", home.join("My Drive"));
        try_add("dropbox", "Dropbox", home.join("Dropbox"));
        try_add("icloud", "iCloud Drive", home.join("iCloudDrive"));
        try_add("nutstore", "Nutstore", home.join("Nutstore"));
    }

    // 仅当 %LOCALAPPDATA%\Google\DriveFS 存在时定向探测 G:-Z:\My Drive，避免盲扫唤醒休眠盘
    if !local_app_data.trim().is_empty() {
        let drive_fs_dir = Path::new(local_app_data.trim()).join("Google").join("DriveFS");
        if dir_exists(&drive_fs_dir) {
            for letter in 'G'..='Z' {
                if let Some(my_drive_dir) = probe_drive_my_drive(letter) {
                    try_add("google-drive", "Google Drive", my_drive_dir);
                }
            }
        }
    }

    out
}

/// 探测本机常见云同步盘目录（OneDrive / Google Drive / Dropbox / iCloud Drive / 坚果云），
/// 带 10 分钟内存缓存，避免打开设置页重复触碰磁盘。
pub fn detect_local_sync_folders() -> Vec<DetectedSyncFolder> {
    use std::sync::{Mutex, OnceLock};
    use std::time::{Duration, Instant};

    struct CacheState {
        key: String,
        at: Option<Instant>,
        folders: Vec<DetectedSyncFolder>,
    }

    static CACHE: OnceLock<Mutex<CacheState>> = OnceLock::new();
    let user_profile = std::env::var("USERPROFILE").unwrap_or_default();
    let local_app_data = std::env::var("LOCALAPPDATA").unwrap_or_default();
    let onedrive = std::env::var("OneDrive").unwrap_or_default();
    let onedrive_consumer = std::env::var("OneDriveConsumer").unwrap_or_default();
    let onedrive_commercial = std::env::var("OneDriveCommercial").unwrap_or_default();
    let cache_key = format!(
        "{user_profile}|{local_app_data}|{onedrive}|{onedrive_consumer}|{onedrive_commercial}"
    );

    let lock = CACHE.get_or_init(|| {
        Mutex::new(CacheState {
            key: String::new(),
            at: None,
            folders: Vec::new(),
        })
    });
    if let Ok(guard) = lock.lock()
        && guard.key == cache_key
        && guard
            .at
            .is_some_and(|t| t.elapsed() < Duration::from_secs(600))
    {
        return guard.folders.clone();
    }

    let out = detect_local_sync_folders_with_probe(
        &user_profile,
        &local_app_data,
        &[&onedrive, &onedrive_consumer, &onedrive_commercial],
        |p| p.is_dir(),
        |letter| {
            let candidate = PathBuf::from(format!("{letter}:\\My Drive"));
            candidate.is_dir().then_some(candidate)
        },
    );

    if let Ok(mut guard) = lock.lock() {
        guard.key = cache_key;
        guard.at = Some(Instant::now());
        guard.folders = out.clone();
    }
    out
}

/// 判定附属数据文件（短语规则/翻译历史/生词本/手势脚本/To Do）在上次同步时间戳之后是否发生修改。
pub fn has_scope_data_modified_after_sync(
    scope: &BackupScope,
    data_dir: &Path,
    last_synced_at_iso: &str,
) -> bool {
    let Some(sync_epoch) = parse_iso_utc_to_unix_secs(last_synced_at_iso) else {
        return false;
    };
    let is_newer = |p: &Path| -> bool {
        fs::metadata(p)
            .ok()
            .and_then(|m| m.modified().ok())
            .and_then(|t| t.duration_since(UNIX_EPOCH).ok())
            .is_some_and(|d| (d.as_secs() as i64) > sync_epoch)
    };
    if scope.include_settings {
        for cand in [
            data_dir.join("config").join("text_expander_rules.json"),
            data_dir.join("translate").join("history.json"),
            data_dir.join("translate").join("vocab.json"),
        ] {
            if is_newer(&cand) {
                return true;
            }
        }
    }
    if scope.include_gesture_scripts {
        let dir = data_dir.join("gestures").join("scripts");
        if let Ok(rd) = fs::read_dir(&dir) {
            for ent in rd.flatten() {
                if is_newer(&ent.path()) {
                    return true;
                }
            }
        }
    }
    if scope.include_todo {
        let todo_dir = data_dir.join("todo");
        if is_newer(&todo_dir.join("todo.db.json")) || is_newer(&todo_dir.join("todo.wal.jsonl")) {
            return true;
        }
    }
    false
}

fn parse_iso_utc_to_unix_secs(raw: &str) -> Option<i64> {
    let s = raw.trim();
    if s.len() < 15 {
        return None;
    }
    let (year, month, day, hour, minute, second): (i32, u32, u32, i64, i64, i64) =
        if s.len() >= 19 && s.as_bytes()[4] == b'-' {
            (
                s[0..4].parse().ok()?,
                s[5..7].parse().ok()?,
                s[8..10].parse().ok()?,
                s[11..13].parse().ok()?,
                s[14..16].parse().ok()?,
                s[17..19].parse().ok()?,
            )
        } else if s.as_bytes()[8] == b'T' {
            // AMZ compact timestamp YYYYMMDDTHHMMSSZ
            (
                s[0..4].parse().ok()?,
                s[4..6].parse().ok()?,
                s[6..8].parse().ok()?,
                s[9..11].parse().ok()?,
                s[11..13].parse().ok()?,
                s[13..15].parse().ok()?,
            )
        } else {
            return None;
        };
    if year < 1970 || !(1..=12).contains(&month) || !(1..=31).contains(&day) {
        return None;
    }
    let y = i64::from(year) - i64::from(month <= 2);
    let era = if y >= 0 { y } else { y - 399 } / 400;
    let yoe = (y - era * 400) as u64;
    let m = u64::from(month);
    let d = u64::from(day);
    let doy = (153 * (if m > 2 { m - 3 } else { m + 9 }) + 2) / 5 + d - 1;
    let doe = yoe * 365 + yoe / 4 - yoe / 100 + doy;
    let days = era * 146_097 + (doe as i64) - 719_468;
    Some(days * 86_400 + hour * 3_600 + minute * 60 + second)
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn detect_local_sync_folders_probes_drive_letters_only_when_google_drivefs_exists() {
        let root = std::env::temp_dir().join(format!("t3k_sync_drivefs_{}", std::process::id()));
        let _ = fs::remove_dir_all(&root);
        let local_app = root.join("LocalAppData");
        let fake_g_my_drive = root.join("FakeDriveG").join("My Drive");
        fs::create_dir_all(&local_app).unwrap();
        fs::create_dir_all(&fake_g_my_drive).unwrap();

        // 1. 无 %LOCALAPPDATA%\Google\DriveFS 时，绝不允许盲扫 G:-Z:
        let mut probed_without_drivefs = Vec::new();
        let res_no_fs = detect_local_sync_folders_with_probe(
            "",
            &local_app.to_string_lossy(),
            &[],
            |p| p.is_dir(),
            |letter| {
                probed_without_drivefs.push(letter);
                None
            },
        );
        assert!(probed_without_drivefs.is_empty());
        assert!(res_no_fs.is_empty());

        // 2. 存在 %LOCALAPPDATA%\Google\DriveFS 时，仅定向扫描 G..=Z 并识别 My Drive
        fs::create_dir_all(local_app.join("Google").join("DriveFS")).unwrap();
        let mut probed_with_drivefs = Vec::new();
        let res_with_fs = detect_local_sync_folders_with_probe(
            "",
            &local_app.to_string_lossy(),
            &[],
            |p| p.is_dir(),
            |letter| {
                probed_with_drivefs.push(letter);
                (letter == 'G').then(|| fake_g_my_drive.clone())
            },
        );
        assert_eq!(probed_with_drivefs, ('G'..='Z').collect::<Vec<char>>());
        assert_eq!(res_with_fs.len(), 1);
        assert_eq!(res_with_fs[0].id, "google-drive");
        assert_eq!(res_with_fs[0].label, "Google Drive");
        assert_eq!(
            res_with_fs[0].path,
            fake_g_my_drive.join("Tools3000Backups").to_string_lossy()
        );

        let _ = fs::remove_dir_all(&root);
    }
}
