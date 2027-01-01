//! `BackupService` 门面与 `t3k-extension-sdk::FeatureModule` 实现（注册 `backup.*` RPC）。

use std::collections::BTreeMap;
use std::fs;
use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_extension_sdk::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, FaultDomain, FeatureModule,
    ModuleDescriptor, RpcError, RpcRegistrationError, RpcRouter,
};
use t3k_logging::t3k_info;
use t3k_system::fs_atomic::atomic_write_str;

use crate::constants::{
    BACKUP_FILE_EXTENSION, BACKUP_FILE_PREFIX, BACKUP_MODULE_ID, ENCRYPTED_BACKUP_FILE_EXTENSION,
    PRE_RESTORE_FILE_PREFIX,
};
use crate::crypto::{dpapi_protect_utf8, dpapi_unprotect_utf8, format_unix_as_amz_date};
use crate::package::{
    BackupExtraSidecars, BackupPackageSummary, BackupProviderType, BackupScope,
    CloudBackupSettings, ConfigMergeOptions, ExtractedBackupPackage, ResolvedBackupConfig,
    build_snapshot_envelope_with_sidecars, clamp_keep_count, compact_todo_database_with_wal,
    compute_normalized_config_fingerprint, create_pre_restore_snapshot, detect_local_sync_folders,
    inspect_package_bytes, merge_restored_config_json, serialize_backup_wire_bytes,
    verify_and_extract_package,
};
use crate::transport::{
    BackupTransport, create_backup_transport, is_safe_backup_file_name, is_safe_backup_local_path,
};

const MAX_GESTURE_SCRIPT_BYTES: u64 = 256 * 1024;

/// 剪贴板备份/还原依赖倒置 Provider 抽象（供 P1 `t3k-app` 注入真实 `t3k-clipboard` SQLite 读写）。
pub trait ClipboardBackupProvider: Send + Sync {
    fn export_clipboard(&self, scope: &BackupScope) -> Result<Value, String>;
    fn restore_clipboard(&self, payload: &Value, scope: &BackupScope) -> Result<usize, String>;
}

/// 本地备份包导出保存对话框回调（供 P1 `t3k-app` 注入 P4 `ShellDialog` 保存框）。
///
/// 参数依次为 `(default_file_name, encrypt, auto_select_path_for_test)`；用户取消返回 `Ok(None)`。
pub type ExportSaveDialogFn =
    Arc<dyn Fn(&str, bool, Option<&str>) -> Result<Option<PathBuf>, String> + Send + Sync>;

struct AppliedPackageOutcome {
    pre_restore_path: String,
    restored_api_secrets: i32,
    todo_restored: bool,
    todo_tasks_restored: usize,
    scripts_restored: usize,
    clipboard_restored_items: usize,
}

struct CollectedSidecars {
    scripts: BTreeMap<String, String>,
    todo_json: Option<Value>,
    clipboard_json: Option<Value>,
    text_expander_rules: Option<Value>,
    translate_history: Option<Value>,
    translate_vocab: Option<Value>,
}

/// 配置备份领域服务门面。
pub struct BackupService {
    config: Arc<ConfigStore>,
    config_file_path: Mutex<Option<PathBuf>>,
    data_dir: Mutex<Option<PathBuf>>,
    transport_override: Mutex<Option<Arc<dyn BackupTransport>>>,
    clipboard_provider: Mutex<Option<Arc<dyn ClipboardBackupProvider>>>,
    export_save_dialog: Mutex<Option<ExportSaveDialogFn>>,
    on_todo_restored: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
    on_config_restored: Mutex<Option<Arc<dyn Fn() + Send + Sync>>>,
}

impl BackupService {
    pub fn new(config: Arc<ConfigStore>) -> Self {
        Self {
            config,
            config_file_path: Mutex::new(None),
            data_dir: Mutex::new(None),
            transport_override: Mutex::new(None),
            clipboard_provider: Mutex::new(None),
            export_save_dialog: Mutex::new(None),
            on_todo_restored: Mutex::new(None),
            on_config_restored: Mutex::new(None),
        }
    }

    pub fn set_export_save_dialog(&self, cb: ExportSaveDialogFn) {
        let mut guard = match self.export_save_dialog.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *guard = Some(cb);
    }

    pub fn set_config_file_path(&self, path: PathBuf) {
        let mut guard = match self.config_file_path.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *guard = Some(path);
    }

    pub fn set_data_dir(&self, dir: PathBuf) {
        let mut guard = match self.data_dir.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *guard = Some(dir);
    }

    /// 注入真实 SQLite 剪贴板备份/还原 Provider（DIP）。
    pub fn set_clipboard_provider(&self, provider: Arc<dyn ClipboardBackupProvider>) {
        let mut guard = match self.clipboard_provider.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *guard = Some(provider);
    }

    pub fn set_on_todo_restored(&self, cb: Arc<dyn Fn() + Send + Sync>) {
        let mut guard = match self.on_todo_restored.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *guard = Some(cb);
    }

    /// 注册配置还原完成回调（供 P1 触发 `domain_sync` 热重载）。
    pub fn set_on_config_restored(&self, cb: Arc<dyn Fn() + Send + Sync>) {
        let mut guard = match self.on_config_restored.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *guard = Some(cb);
    }

    pub fn set_transport_override(&self, transport: Option<Arc<dyn BackupTransport>>) {
        let mut guard = match self.transport_override.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *guard = transport;
    }

    fn effective_data_dir(&self) -> Option<PathBuf> {
        if let Some(d) = self
            .data_dir
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone()
        {
            return Some(d);
        }
        self.config_file_path
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .as_ref()
            .and_then(|p| p.parent().map(Path::to_path_buf))
    }

    fn collect_sidecar_assets(&self, scope: &BackupScope) -> CollectedSidecars {
        let mut out = CollectedSidecars {
            scripts: BTreeMap::new(),
            todo_json: None,
            clipboard_json: None,
            text_expander_rules: None,
            translate_history: None,
            translate_vocab: None,
        };
        let data_dir_opt = self.effective_data_dir();

        if scope.include_settings
            && let Some(ref data_dir) = data_dir_opt
        {
            for cand in [
                data_dir.join("config").join("text_expander_rules.json"),
                data_dir.join("text_expander_rules.json"),
            ] {
                if let Ok(raw) = fs::read_to_string(&cand)
                    && let Ok(parsed) = serde_json::from_str::<Value>(&raw)
                {
                    out.text_expander_rules = Some(parsed);
                    break;
                }
            }
            for cand in [
                data_dir.join("translate").join("history.json"),
                data_dir.join("translate_history.json"),
            ] {
                if let Ok(raw) = fs::read_to_string(&cand)
                    && let Ok(parsed) = serde_json::from_str::<Value>(&raw)
                {
                    out.translate_history = Some(parsed);
                    break;
                }
            }
            for cand in [
                data_dir.join("translate").join("vocab.json"),
                data_dir.join("translate_vocab.json"),
            ] {
                if let Ok(raw) = fs::read_to_string(&cand)
                    && let Ok(parsed) = serde_json::from_str::<Value>(&raw)
                {
                    out.translate_vocab = Some(parsed);
                    break;
                }
            }
        }

        // 自定义手势脚本：严格扫描 data_dir/gestures/scripts/*.lua (<=256KB)，key 用纯文件名不带 '/'
        if scope.include_gesture_scripts
            && let Some(ref data_dir) = data_dir_opt
        {
            let scripts_dir = data_dir.join("gestures").join("scripts");
            if let Ok(rd) = fs::read_dir(&scripts_dir) {
                for ent in rd.flatten() {
                    let p = ent.path();
                    if !p.is_file() {
                        continue;
                    }
                    let Some(name) = p.file_name().and_then(|s| s.to_str()) else {
                        continue;
                    };
                    if !name.to_ascii_lowercase().ends_with(".lua")
                        || !is_safe_backup_file_name(name)
                    {
                        continue;
                    }
                    let Ok(meta) = fs::metadata(&p) else {
                        continue;
                    };
                    if meta.len() > MAX_GESTURE_SCRIPT_BYTES {
                        continue;
                    }
                    if let Ok(content) = fs::read_to_string(&p) {
                        out.scripts.insert(name.to_string(), content);
                    }
                }
            }
        }

        // To Do 数据库：1:1 重放合并 WAL 事务，杜绝非标准 `_walLines`
        if scope.include_todo
            && let Some(ref data_dir) = data_dir_opt
        {
            let todo_dir = data_dir.join("todo");
            let db_path = todo_dir.join("todo.db.json");
            let wal_path = todo_dir.join("todo.wal.jsonl");
            let has_snapshot = db_path.is_file();
            let wal_text = fs::read_to_string(&wal_path).unwrap_or_default();
            if has_snapshot || !wal_text.trim().is_empty() {
                let base_db = fs::read_to_string(&db_path)
                    .ok()
                    .and_then(|raw| serde_json::from_str::<Value>(&raw).ok());
                out.todo_json = Some(compact_todo_database_with_wal(base_db.as_ref(), &wal_text));
            }
        }

        // 剪贴板：优先调用注入的真实 SQLite Provider，无注入时回退历史 JSON
        if scope.include_clipboard {
            let prov_opt = self
                .clipboard_provider
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone();
            if let Some(prov) = prov_opt {
                if let Ok(val) = prov.export_clipboard(scope)
                    && val.is_object()
                {
                    out.clipboard_json = Some(val);
                }
            } else if let Some(ref data_dir) = data_dir_opt {
                for cand in [
                    data_dir.join("clipboard").join("clipboard_history.json"),
                    data_dir.join("clipboard_history.json"),
                ] {
                    if let Ok(raw) = fs::read_to_string(&cand)
                        && let Ok(parsed) = serde_json::from_str::<Value>(&raw)
                    {
                        out.clipboard_json = Some(parsed);
                        break;
                    }
                }
            }
        }

        out
    }

    fn apply_extracted_package(
        &self,
        extracted: &ExtractedBackupPackage,
        resolved: &ResolvedBackupConfig,
        scope_override: Option<&BackupScope>,
    ) -> Result<AppliedPackageOutcome, String> {
        let effective_scope = scope_override
            .map(BackupScope::sanitized)
            .unwrap_or_else(|| resolved.settings.scope.sanitized());
        let local_full = self.config.snapshot();
        let local_backup = local_full
            .get("backup")
            .cloned()
            .unwrap_or_else(|| json!({}));

        // 恢复前强制生成 pre-restore 保险快照（若已绑定配置文件路径）
        let mut pre_restore_path = String::new();
        let cfg_path_opt = self
            .config_file_path
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .clone();
        if let Some(cfg_path) = cfg_path_opt {
            let p = create_pre_restore_snapshot(&cfg_path, &local_full)?;
            pre_restore_path = p.to_string_lossy().to_string();
        }

        let mut restored_api_secrets = 0i32;
        if effective_scope.include_settings && extracted.config_json.is_object() {
            let merged = merge_restored_config_json(
                &local_full,
                &extracted.config_json,
                &local_backup,
                &extracted.portable_secrets_json,
                ConfigMergeOptions {
                    preserve_machine_local_paths: effective_scope.preserve_machine_local_paths,
                    apply_portable_api_secrets: extracted.summary.encrypted
                        && effective_scope.include_api_secrets,
                },
            );
            restored_api_secrets = merged.restored_api_secrets;
            self.config.set_value("/", merged.merged_config)?;
        }

        let mut todo_restored = false;
        let mut todo_tasks_restored = 0usize;
        let mut scripts_restored = 0usize;
        let mut clipboard_restored_items = 0usize;
        if let Some(data_dir) = self.effective_data_dir() {
            // 还原配置域附属文件（text_expander_rules.json / translate/history.json / translate/vocab.json）
            if effective_scope.include_settings {
                if !extracted.text_expander_rules_json.is_null()
                    && let Ok(s) = serde_json::to_string_pretty(&extracted.text_expander_rules_json)
                {
                    let cfg_dir = data_dir.join("config");
                    let _ = fs::create_dir_all(&cfg_dir);
                    let _ = atomic_write_str(&cfg_dir.join("text_expander_rules.json"), &s);
                }
                if !extracted.translate_history_json.is_null()
                    && let Ok(s) = serde_json::to_string_pretty(&extracted.translate_history_json)
                {
                    let tr_dir = data_dir.join("translate");
                    let _ = fs::create_dir_all(&tr_dir);
                    let _ = atomic_write_str(&tr_dir.join("history.json"), &s);
                }
                if !extracted.translate_vocab_json.is_null()
                    && let Ok(s) = serde_json::to_string_pretty(&extracted.translate_vocab_json)
                {
                    let tr_dir = data_dir.join("translate");
                    let _ = fs::create_dir_all(&tr_dir);
                    let _ = atomic_write_str(&tr_dir.join("vocab.json"), &s);
                }
            }

            // 还原自定义手势脚本：严格限定 gestures/scripts/<safe_name>.lua
            if effective_scope.include_gesture_scripts && !extracted.custom_scripts_json.is_empty()
            {
                let scripts_dir = data_dir.join("gestures").join("scripts");
                let _ = fs::create_dir_all(&scripts_dir);
                for (raw_name, body) in &extracted.custom_scripts_json {
                    let leaf = raw_name.rsplit(['/', '\\']).next().unwrap_or(raw_name);
                    if !is_safe_backup_file_name(leaf)
                        || !leaf.to_ascii_lowercase().ends_with(".lua")
                        || (body.len() as u64) > MAX_GESTURE_SCRIPT_BYTES
                    {
                        continue;
                    }
                    let dst = scripts_dir.join(leaf);
                    if atomic_write_str(&dst, body).is_ok() {
                        scripts_restored += 1;
                    }
                }
            }

            // 还原 To Do 数据库：恢复前先写 todo.pre-restore-* 保险快照，写入标准压实库并清空旧 WAL
            if effective_scope.include_todo
                && !extracted.todo_db_json.is_null()
                && extracted.todo_db_json.is_object()
            {
                let todo_dir = data_dir.join("todo");
                let _ = fs::create_dir_all(&todo_dir);
                let db_path = todo_dir.join("todo.db.json");
                let wal_path = todo_dir.join("todo.wal.jsonl");
                if db_path.is_file() || wal_path.is_file() {
                    let old_db = fs::read_to_string(&db_path)
                        .ok()
                        .and_then(|raw| serde_json::from_str::<Value>(&raw).ok());
                    let old_wal = fs::read_to_string(&wal_path).unwrap_or_default();
                    let compacted_old = compact_todo_database_with_wal(old_db.as_ref(), &old_wal);
                    if let Ok(old_str) = serde_json::to_string_pretty(&compacted_old) {
                        let now_unix = std::time::SystemTime::now()
                            .duration_since(std::time::UNIX_EPOCH)
                            .map(|d| d.as_secs() as i64)
                            .unwrap_or(0);
                        let stamp = format_unix_as_amz_date(now_unix);
                        let pre_todo = todo_dir.join(format!("{PRE_RESTORE_FILE_PREFIX}todo-{stamp}.json"));
                        let _ = atomic_write_str(&pre_todo, &old_str);
                    }
                }

                // 兼容还原旧版含 _walLines 的包或标准压实包
                let mut db_clean = extracted.todo_db_json.clone();
                let wal_text = db_clean
                    .as_object_mut()
                    .and_then(|obj| obj.remove("_walLines"))
                    .and_then(|v| v.as_array().cloned())
                    .map(|arr| {
                        arr.iter()
                            .filter_map(Value::as_str)
                            .collect::<Vec<_>>()
                            .join("\n")
                    })
                    .unwrap_or_default();
                let compacted = compact_todo_database_with_wal(Some(&db_clean), &wal_text);
                if let Ok(db_str) = serde_json::to_string_pretty(&compacted)
                    && atomic_write_str(&db_path, &db_str).is_ok()
                {
                    let _ = atomic_write_str(&wal_path, "");
                    todo_restored = true;
                    todo_tasks_restored = compacted
                        .get("tasks")
                        .and_then(Value::as_array)
                        .map_or(extracted.summary.todo_task_count.max(0) as usize, Vec::len);
                }
            }

            // 还原剪贴板历史（优先调用注入的真实 SQLite Provider，否则回退 JSON 文件）
            if effective_scope.include_clipboard && !extracted.clipboard_json.is_null() {
                let prov_opt = self
                    .clipboard_provider
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone();
                if let Some(prov) = prov_opt {
                    if let Ok(cnt) = prov.restore_clipboard(&extracted.clipboard_json, &effective_scope)
                    {
                        clipboard_restored_items = cnt;
                    }
                } else if let Ok(cb_str) = serde_json::to_string_pretty(&extracted.clipboard_json) {
                    let cb_dir = data_dir.join("clipboard");
                    let _ = fs::create_dir_all(&cb_dir);
                    if atomic_write_str(&cb_dir.join("clipboard_history.json"), &cb_str).is_ok() {
                        clipboard_restored_items = extracted
                            .clipboard_json
                            .get("items")
                            .and_then(Value::as_array)
                            .map_or(1, Vec::len);
                    }
                }
            }
        }

        if todo_restored
            && let Some(cb) = self
                .on_todo_restored
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone()
        {
            cb();
        }
        if effective_scope.include_settings
            && let Some(cb) = self
                .on_config_restored
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .clone()
        {
            cb();
        }

        Ok(AppliedPackageOutcome {
            pre_restore_path,
            restored_api_secrets,
            todo_restored,
            todo_tasks_restored,
            scripts_restored,
            clipboard_restored_items,
        })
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
            last_backup_at_iso: self
                .config
                .get_or("/backup/lastBackupAtIso", String::new()),
            last_backup_status: self
                .config
                .get_or("/backup/lastBackupStatus", String::new()),
            last_backup_file: self.config.get_or("/backup/lastBackupFile", String::new()),
            ..defaults
        }
    }

    /// 保存云备份设置并强制使用 Windows DPAPI 加密凭据落盘（支持 `preserveEmptyConnectionFields`/`fromSyncAction`/`clear*`）。
    pub fn save_settings_from_json(&self, params: &Value) -> Result<CloudBackupSettings, String> {
        let mut s = self.get_settings();
        if let Some(obj) = params.as_object() {
            let preserve_empty = obj
                .get("preserveEmptyConnectionFields")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                || obj
                    .get("fromSyncAction")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);

            let apply_conn_str = |key: &str, clear_key: &str, target: &mut String| {
                if obj
                    .get(clear_key)
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    target.clear();
                    return;
                }
                let Some(incoming) = obj.get(key).and_then(Value::as_str) else {
                    return;
                };
                let trimmed = incoming.trim();
                if preserve_empty && trimmed.is_empty() && !target.trim().is_empty() {
                    return;
                }
                *target = trimmed.to_string();
            };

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

            apply_conn_str("folderPath", "clearFolderPath", &mut s.folder_path);
            apply_conn_str("webdavUrl", "clearWebdavUrl", &mut s.webdav_url);
            apply_conn_str("webdavUsername", "clearWebdavUsername", &mut s.webdav_username);
            apply_conn_str("s3Endpoint", "clearS3Endpoint", &mut s.s3_endpoint);
            apply_conn_str("s3Region", "clearS3Region", &mut s.s3_region);
            apply_conn_str("s3Bucket", "clearS3Bucket", &mut s.s3_bucket);
            apply_conn_str("s3Prefix", "clearS3Prefix", &mut s.s3_prefix);
            apply_conn_str("s3AccessKeyId", "clearS3AccessKeyId", &mut s.s3_access_key_id);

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
        self.resolve_runtime_config_with_draft(None)
    }

    /// 解析运行时云备份配置，支持前端未保存的 `draft` 临时覆盖（用于 testConnection/listSnapshots/checkSyncStatus/syncNow）。
    pub fn resolve_runtime_config_with_draft(
        &self,
        draft_override: Option<&Value>,
    ) -> ResolvedBackupConfig {
        let settings = self.get_settings();
        let webdav_enc: String = self
            .config
            .get_or("/backup/webdavPasswordEnc", String::new());
        let s3_enc: String = self.config.get_or("/backup/s3SecretKeyEnc", String::new());
        let pass_enc: String = self
            .config
            .get_or("/backup/encryptionPassphraseEnc", String::new());

        let mut resolved = ResolvedBackupConfig {
            settings,
            webdav_password: dpapi_unprotect_utf8(&webdav_enc).unwrap_or_default(),
            s3_secret_key: dpapi_unprotect_utf8(&s3_enc).unwrap_or_default(),
            encryption_passphrase: dpapi_unprotect_utf8(&pass_enc).unwrap_or_default(),
        };

        if let Some(d) = draft_override.and_then(Value::as_object) {
            let preserve_empty = d
                .get("preserveEmptyConnectionFields")
                .and_then(Value::as_bool)
                .unwrap_or(false)
                || d.get("fromSyncAction")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
            let apply_str = |key: &str, target: &mut String, keep_non_empty_default: bool| {
                if let Some(val) = d.get(key).and_then(Value::as_str) {
                    let trimmed = val.trim();
                    if (preserve_empty || keep_non_empty_default)
                        && trimmed.is_empty()
                        && !target.trim().is_empty()
                    {
                        return;
                    }
                    *target = trimmed.to_string();
                }
            };
            if let Some(p) = d.get("provider").and_then(Value::as_str) {
                let parsed = BackupProviderType::parse(p);
                if parsed != BackupProviderType::None {
                    resolved.settings.provider = parsed;
                }
            }
            if let Some(v) = d.get("keepCount").and_then(Value::as_i64) {
                resolved.settings.keep_count = clamp_keep_count(v as i32);
            }
            if let Some(v) = d.get("encryptionEnabled").and_then(Value::as_bool) {
                resolved.settings.encryption_enabled = v;
            }
            if let Some(scope_val) = d.get("scope")
                && let Ok(sc) = serde_json::from_value::<BackupScope>(scope_val.clone())
            {
                resolved.settings.scope = sc.sanitized();
            }
            apply_str("folderPath", &mut resolved.settings.folder_path, false);
            apply_str("webdavUrl", &mut resolved.settings.webdav_url, false);
            apply_str("webdavUsername", &mut resolved.settings.webdav_username, false);
            if let Some(pw) = d.get("webdavPassword").and_then(Value::as_str)
                && !pw.is_empty()
            {
                resolved.webdav_password = pw.to_string();
            }
            apply_str("s3Endpoint", &mut resolved.settings.s3_endpoint, false);
            apply_str("s3Region", &mut resolved.settings.s3_region, true);
            apply_str("s3Bucket", &mut resolved.settings.s3_bucket, false);
            apply_str("s3Prefix", &mut resolved.settings.s3_prefix, true);
            apply_str("s3AccessKeyId", &mut resolved.settings.s3_access_key_id, false);
            if let Some(sk) = d.get("s3SecretKey").and_then(Value::as_str)
                && !sk.is_empty()
            {
                resolved.s3_secret_key = sk.to_string();
            }
            if let Some(v) = d.get("s3ForcePathStyle").and_then(Value::as_bool) {
                resolved.settings.s3_force_path_style = v;
            }
            if let Some(pp) = d
                .get("encryptionPassphrase")
                .or_else(|| d.get("passphrase"))
                .and_then(Value::as_str)
                && !pp.is_empty()
            {
                resolved.encryption_passphrase = pp.to_string();
            }
        }
        resolved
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
        self.backup_now_with_resolved(&self.resolve_runtime_config(), "")
    }

    pub fn backup_now_with_resolved(
        &self,
        resolved: &ResolvedBackupConfig,
        passphrase_override: &str,
    ) -> Result<Value, String> {
        let transport = self.resolve_transport(resolved)?;
        let full_cfg = self.config.snapshot();
        let sidecars = self.collect_sidecar_assets(&resolved.settings.scope);
        let extra = BackupExtraSidecars {
            text_expander_rules: sidecars.text_expander_rules.as_ref(),
            translate_history: sidecars.translate_history.as_ref(),
            translate_vocab: sidecars.translate_vocab.as_ref(),
        };
        let envelope = build_snapshot_envelope_with_sidecars(
            &full_cfg,
            &resolved.settings.scope,
            &sidecars.scripts,
            sidecars.todo_json.as_ref(),
            sidecars.clipboard_json.as_ref(),
            &extra,
            resolved.settings.encryption_enabled,
        );
        let effective_pass = if passphrase_override.is_empty() {
            resolved.encryption_passphrase.as_str()
        } else {
            passphrase_override
        };
        let wire = serialize_backup_wire_bytes(
            &envelope,
            resolved.settings.encryption_enabled,
            effective_pass,
        )
        .map_err(str::to_string)?;

        let ext = if resolved.settings.encryption_enabled {
            ENCRYPTED_BACKUP_FILE_EXTENSION
        } else {
            BACKUP_FILE_EXTENSION
        };
        let now_unix = std::time::SystemTime::now()
            .duration_since(std::time::UNIX_EPOCH)
            .map(|d| d.as_secs() as i64)
            .unwrap_or(0);
        let stamp = format_unix_as_amz_date(now_unix);
        let file_name = format!("{BACKUP_FILE_PREFIX}{stamp}{ext}");
        if let Err(err) = transport.upload_snapshot(&file_name, &wire) {
            let _ = self
                .config
                .set_value("/backup/lastBackupStatus", Value::String(format!("error:{err}")));
            return Err(err);
        }

        // 按 keep_count 自动裁剪远端最旧受管快照（按 id 降序保留最新 N 份）
        let mut pruned_count = 0usize;
        let keep = clamp_keep_count(resolved.settings.keep_count) as usize;
        if let Ok(mut list) = transport.list_snapshots()
            && list.len() > keep
        {
            list.sort_by(|a, b| b.id.cmp(&a.id));
            for old in list.into_iter().skip(keep) {
                if old.id != file_name && transport.delete_snapshot(&old.id).is_ok() {
                    pruned_count += 1;
                }
            }
        }

        let fp = compute_normalized_config_fingerprint(&full_cfg);
        let _ = self
            .config
            .set_value("/backup/lastSyncedSnapshotId", Value::String(file_name.clone()));
        let _ = self
            .config
            .set_value("/backup/lastSyncedConfigSha256", Value::String(fp));
        let _ = self
            .config
            .set_value("/backup/lastSyncedAtIso", Value::String(stamp.clone()));
        let _ = self
            .config
            .set_value("/backup/lastBackupAtIso", Value::String(stamp.clone()));
        let _ = self
            .config
            .set_value("/backup/lastBackupStatus", Value::String("ok".to_string()));
        let _ = self
            .config
            .set_value("/backup/lastBackupFile", Value::String(file_name.clone()));

        Ok(json!({
            "success": true,
            "snapshotName": file_name,
            "bytesTransferred": wire.len(),
            "encrypted": resolved.settings.encryption_enabled,
            "prunedSnapshots": pruned_count,
            "lastBackupAtIso": stamp,
        }))
    }

    pub fn inspect_local_file(
        &self,
        path: &Path,
        passphrase_override: &str,
    ) -> Result<BackupPackageSummary, String> {
        let raw = fs::read_to_string(path).map_err(|e| format!("read backup file failed: {e}"))?;
        let resolved = self.resolve_runtime_config();
        let effective_pass = if passphrase_override.is_empty() {
            resolved.encryption_passphrase.as_str()
        } else {
            passphrase_override
        };
        inspect_package_bytes(&raw, effective_pass).map_err(str::to_string)
    }

    pub fn import_local_package(
        &self,
        path: &Path,
        passphrase_override: &str,
    ) -> Result<Value, String> {
        self.import_local_package_with_scope(path, passphrase_override, None)
    }

    pub fn import_local_package_with_scope(
        &self,
        path: &Path,
        passphrase_override: &str,
        scope_override: Option<&BackupScope>,
    ) -> Result<Value, String> {
        let raw = fs::read_to_string(path).map_err(|e| format!("read backup file failed: {e}"))?;
        let resolved = self.resolve_runtime_config();
        let effective_pass = if passphrase_override.is_empty() {
            resolved.encryption_passphrase.as_str()
        } else {
            passphrase_override
        };
        let extracted = verify_and_extract_package(&raw, effective_pass).map_err(str::to_string)?;
        let out = self.apply_extracted_package(&extracted, &resolved, scope_override)?;
        let path_str = path.display().to_string();
        Ok(json!({
            "success": true,
            "path": path_str,
            "filePath": path_str,
            "preRestoreBackupPath": out.pre_restore_path,
            "restoredApiSecrets": out.restored_api_secrets,
            "todoRestored": out.todo_restored,
            "restoredTodoTasks": out.todo_tasks_restored,
            "scriptsRestored": out.scripts_restored,
            "restoredGestureScripts": out.scripts_restored,
            "clipboardRestoredItems": out.clipboard_restored_items,
            "restoredClipboardItems": out.clipboard_restored_items,
            "summary": extracted.summary,
        }))
    }

    /// 真连远端探测云端快照状态（返回 `syncState` / `remoteHasNewerSnapshot` / `remoteLatestSnapshotId` / `snapshots`）。
    pub fn check_sync_status_with_draft(
        &self,
        draft_override: Option<&Value>,
        passphrase_override: &str,
    ) -> Result<Value, String> {
        let resolved = self.resolve_runtime_config_with_draft(draft_override);
        let transport = self.resolve_transport(&resolved)?;
        let mut snapshots = transport.list_snapshots()?;
        snapshots.sort_by(|a, b| b.id.cmp(&a.id));

        let full_cfg = self.config.snapshot();
        let local_fp = compute_normalized_config_fingerprint(&full_cfg);
        let last_synced_sha = &resolved.settings.last_synced_config_sha256;
        let last_synced_id = &resolved.settings.last_synced_snapshot_id;
        let local_changed = !last_synced_sha.is_empty() && local_fp != *last_synced_sha;

        if snapshots.is_empty() {
            return Ok(json!({
                "success": true,
                "syncState": "no_remote",
                "syncDirection": "push",
                "localFingerprint": local_fp,
                "localHasUnsyncedChanges": true,
                "remoteHasNewerSnapshot": false,
                "remoteLatestSnapshotId": "",
                "remoteLatestModifiedAt": "",
                "remoteLatestMachine": "",
                "remoteLatestAppVersion": "",
                "snapshots": snapshots,
                "message": "no_remote",
            }));
        }

        let latest = snapshots[0].clone();
        let effective_pass = if passphrase_override.is_empty() {
            resolved.encryption_passphrase.as_str()
        } else {
            passphrase_override
        };

        let mut remote_fp = String::new();
        let mut remote_machine = String::new();
        let mut remote_app_ver = String::new();
        let mut summary_opt: Option<BackupPackageSummary> = None;
        if let Ok(wire) = transport.download_snapshot(&latest.id)
            && let Ok(summary) = inspect_package_bytes(&wire, effective_pass)
        {
            remote_machine = summary.machine_name.clone();
            remote_app_ver = summary.app_version.clone();
            if !summary.requires_passphrase {
                remote_fp = summary.content_fingerprint.clone();
            }
            summary_opt = Some(summary);
        }

        if !remote_fp.is_empty() && remote_fp == local_fp {
            return Ok(json!({
                "success": true,
                "syncState": "in_sync",
                "syncDirection": "none",
                "localFingerprint": local_fp,
                "localHasUnsyncedChanges": false,
                "remoteHasNewerSnapshot": false,
                "remoteLatestSnapshotId": latest.id,
                "remoteLatestModifiedAt": latest.modified_at_iso,
                "remoteLatestMachine": remote_machine,
                "remoteLatestAppVersion": remote_app_ver,
                "summary": summary_opt,
                "snapshots": snapshots,
                "message": "in_sync",
            }));
        }

        let remote_changed = last_synced_id.is_empty() || latest.id != *last_synced_id;
        let local_has_unsynced = local_changed || last_synced_sha.is_empty();
        let (sync_state, sync_dir, msg) = if last_synced_id.is_empty() {
            // 首次建链且本地与远端指纹不一致：强制冲突确认，绝不静默互相覆盖
            ("conflict", "conflict", "sync_first_link_confirm")
        } else if local_changed && remote_changed {
            ("conflict", "conflict", "sync_conflict")
        } else if remote_changed && !local_changed {
            ("pull_recommended", "pull", "pull_recommended")
        } else {
            ("push_recommended", "push", "push_recommended")
        };

        Ok(json!({
            "success": true,
            "syncState": sync_state,
            "syncDirection": sync_dir,
            "localFingerprint": local_fp,
            "localHasUnsyncedChanges": local_has_unsynced,
            "remoteHasNewerSnapshot": remote_changed,
            "remoteLatestSnapshotId": latest.id,
            "remoteLatestModifiedAt": latest.modified_at_iso,
            "remoteLatestMachine": remote_machine,
            "remoteLatestAppVersion": remote_app_ver,
            "summary": summary_opt,
            "snapshots": snapshots,
            "message": msg,
        }))
    }

    pub fn sync_now(&self, force_upload: bool) -> Result<Value, String> {
        let dir = if force_upload { "push" } else { "auto" };
        self.sync_now_with_options(dir, "", None, force_upload)
    }

    /// 完整双向同步引擎：支持 `direction` (`"auto"|"push"|"pull_latest"`), `passphrase`, `draft` 与首次建链冲突检测。
    pub fn sync_now_with_options(
        &self,
        direction: &str,
        passphrase_override: &str,
        draft_override: Option<&Value>,
        force_upload: bool,
    ) -> Result<Value, String> {
        let resolved = self.resolve_runtime_config_with_draft(draft_override);
        let dir_norm = direction.trim().to_ascii_lowercase();

        if force_upload || dir_norm == "push" {
            let mut res = self.backup_now_with_resolved(&resolved, passphrase_override)?;
            if let Some(obj) = res.as_object_mut() {
                obj.insert("direction".to_string(), json!("pushed"));
                obj.insert("syncState".to_string(), json!("in_sync"));
                obj.insert("conflict".to_string(), json!(false));
            }
            return Ok(res);
        }

        let status = self.check_sync_status_with_draft(draft_override, passphrase_override)?;
        let sync_state = status
            .get("syncState")
            .and_then(Value::as_str)
            .unwrap_or("push_recommended");
        let latest_id = status
            .get("remoteLatestSnapshotId")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string();

        if dir_norm == "pull_latest" || dir_norm == "pull" {
            if latest_id.is_empty() {
                return Err("no_remote_snapshots".to_string());
            }
            let mut res = self.restore_snapshot_with_options(
                &latest_id,
                passphrase_override,
                draft_override,
                None,
            )?;
            let new_fp = compute_normalized_config_fingerprint(&self.config.snapshot());
            let _ = self
                .config
                .set_value("/backup/lastSyncedSnapshotId", Value::String(latest_id));
            let _ = self
                .config
                .set_value("/backup/lastSyncedConfigSha256", Value::String(new_fp));
            if let Some(obj) = res.as_object_mut() {
                obj.insert("direction".to_string(), json!("pulled"));
                obj.insert("syncState".to_string(), json!("in_sync"));
                obj.insert("conflict".to_string(), json!(false));
            }
            return Ok(res);
        }

        // direction == "auto"
        match sync_state {
            "in_sync" => Ok(json!({
                "success": true,
                "direction": "none",
                "syncState": "in_sync",
                "conflict": false,
                "remoteLatestSnapshotId": latest_id,
                "message": "already_in_sync",
            })),
            "conflict" => Ok(json!({
                "success": false,
                "conflict": true,
                "syncState": "conflict",
                "direction": "conflict",
                "localFingerprint": status["localFingerprint"],
                "remoteLatestSnapshotId": latest_id,
                "remoteLatestModifiedAt": status["remoteLatestModifiedAt"],
                "remoteLatestMachine": status["remoteLatestMachine"],
                "remoteLatestAppVersion": status["remoteLatestAppVersion"],
                "lastSyncedSnapshotId": resolved.settings.last_synced_snapshot_id,
                "error": status["message"],
            })),
            "pull_recommended" if !latest_id.is_empty() => {
                let mut res = self.restore_snapshot_with_options(
                    &latest_id,
                    passphrase_override,
                    draft_override,
                    None,
                )?;
                let new_fp = compute_normalized_config_fingerprint(&self.config.snapshot());
                let _ = self
                    .config
                    .set_value("/backup/lastSyncedSnapshotId", Value::String(latest_id));
                let _ = self
                    .config
                    .set_value("/backup/lastSyncedConfigSha256", Value::String(new_fp));
                if let Some(obj) = res.as_object_mut() {
                    obj.insert("direction".to_string(), json!("pulled"));
                    obj.insert("syncState".to_string(), json!("in_sync"));
                    obj.insert("conflict".to_string(), json!(false));
                }
                Ok(res)
            }
            _ => {
                let mut res = self.backup_now_with_resolved(&resolved, passphrase_override)?;
                if let Some(obj) = res.as_object_mut() {
                    obj.insert("direction".to_string(), json!("pushed"));
                    obj.insert("syncState".to_string(), json!("in_sync"));
                    obj.insert("conflict".to_string(), json!(false));
                }
                Ok(res)
            }
        }
    }

    pub fn restore_snapshot(
        &self,
        snapshot_id: &str,
        passphrase_override: &str,
    ) -> Result<Value, String> {
        self.restore_snapshot_with_options(snapshot_id, passphrase_override, None, None)
    }

    pub fn restore_snapshot_with_options(
        &self,
        snapshot_id: &str,
        passphrase_override: &str,
        draft_override: Option<&Value>,
        scope_override: Option<&BackupScope>,
    ) -> Result<Value, String> {
        let resolved = self.resolve_runtime_config_with_draft(draft_override);
        let transport = self.resolve_transport(&resolved)?;
        let raw = transport.download_snapshot(snapshot_id)?;
        let effective_pass = if passphrase_override.is_empty() {
            resolved.encryption_passphrase.as_str()
        } else {
            passphrase_override
        };
        let extracted = verify_and_extract_package(&raw, effective_pass).map_err(str::to_string)?;
        let out = self.apply_extracted_package(&extracted, &resolved, scope_override)?;

        Ok(json!({
            "success": true,
            "snapshotName": snapshot_id,
            "preRestoreBackupPath": out.pre_restore_path,
            "restoredApiSecrets": out.restored_api_secrets,
            "todoRestored": out.todo_restored,
            "restoredTodoTasks": out.todo_tasks_restored,
            "scriptsRestored": out.scripts_restored,
            "restoredGestureScripts": out.scripts_restored,
            "clipboardRestoredItems": out.clipboard_restored_items,
            "restoredClipboardItems": out.clipboard_restored_items,
            "preservedLocalPaths": scope_override
                .map(|s| s.preserve_machine_local_paths)
                .unwrap_or(resolved.settings.scope.preserve_machine_local_paths),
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
            let mut val = serde_json::to_value(s)
                .map_err(|e| RpcError::new("SERIALIZE_ERROR", e.to_string()))?;
            if let Some(obj) = val.as_object_mut() {
                obj.insert(
                    "detectedFolders".to_string(),
                    json!(detect_local_sync_folders()),
                );
            }
            Ok(val)
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "backup.saveSettings", move |req| {
            let saved = svc
                .save_settings_from_json(&req.payload)
                .map_err(|e| RpcError::new("SAVE_SETTINGS_FAILED", e))?;
            serde_json::to_value(saved).map_err(|e| RpcError::new("SERIALIZE_ERROR", e.to_string()))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "backup.testConnection", move |req| {
            let draft = req.payload.get("draft").or_else(|| {
                req.payload
                    .as_object()
                    .filter(|m| !m.is_empty())
                    .map(|_| &req.payload)
            });
            let resolved = svc.resolve_runtime_config_with_draft(draft);
            let transport = svc
                .resolve_transport(&resolved)
                .map_err(|e| RpcError::new("TRANSPORT_ERROR", e))?;
            let detail = transport
                .test_connection()
                .map_err(|e| RpcError::new("CONNECTION_FAILED", e))?;
            Ok(json!({ "success": true, "detail": detail }))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "backup.backupNow", move |req| {
            let draft = req.payload.get("draft");
            let passphrase = req
                .payload
                .get("passphrase")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let resolved = svc.resolve_runtime_config_with_draft(draft);
            svc.backup_now_with_resolved(&resolved, passphrase)
                .map_err(|e| RpcError::new("BACKUP_FAILED", e))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "backup.listSnapshots", move |req| {
            let draft = req.payload.get("draft");
            let resolved = svc.resolve_runtime_config_with_draft(draft);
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
            let draft = req.payload.get("draft");
            let resolved = svc.resolve_runtime_config_with_draft(draft);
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
            let draft = req.payload.get("draft");
            let scope_override = req
                .payload
                .get("scope")
                .and_then(|v| serde_json::from_value::<BackupScope>(v.clone()).ok())
                .map(|sc| sc.sanitized());
            svc.restore_snapshot_with_options(
                snapshot_id,
                passphrase,
                draft,
                scope_override.as_ref(),
            )
            .map_err(|e| RpcError::new("RESTORE_FAILED", e))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "backup.exportLocalPackage", move |req| {
            let resolved = svc.resolve_runtime_config();
            let encrypt = req
                .payload
                .get("encrypt")
                .and_then(Value::as_bool)
                .unwrap_or(resolved.settings.encryption_enabled);
            let passphrase = req
                .payload
                .get("passphrase")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .unwrap_or(resolved.encryption_passphrase.as_str());
            let scope = req
                .payload
                .get("scope")
                .and_then(|v| serde_json::from_value::<BackupScope>(v.clone()).ok())
                .map(|sc| sc.sanitized())
                .unwrap_or_else(|| resolved.settings.scope.clone());
            let full_cfg = svc.config.snapshot();
            let sidecars = svc.collect_sidecar_assets(&scope);
            let extra = BackupExtraSidecars {
                text_expander_rules: sidecars.text_expander_rules.as_ref(),
                translate_history: sidecars.translate_history.as_ref(),
                translate_vocab: sidecars.translate_vocab.as_ref(),
            };
            let env = build_snapshot_envelope_with_sidecars(
                &full_cfg,
                &scope,
                &sidecars.scripts,
                sidecars.todo_json.as_ref(),
                sidecars.clipboard_json.as_ref(),
                &extra,
                encrypt,
            );
            let wire = serialize_backup_wire_bytes(&env, encrypt, passphrase)
                .map_err(|e| RpcError::new("EXPORT_FAILED", e))?;
            let explicit_path = req
                .payload
                .get("path")
                .or_else(|| req.payload.get("outputPath"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from);
            let target_path = if let Some(p) = explicit_path {
                p
            } else {
                let dlg_opt = svc
                    .export_save_dialog
                    .lock()
                    .unwrap_or_else(|p| p.into_inner())
                    .clone();
                let Some(dlg_fn) = dlg_opt else {
                    return Err(RpcError::new(
                        "INVALID_PARAMS",
                        "missing export 'path' and no save dialog configured",
                    ));
                };
                let now_unix = std::time::SystemTime::now()
                    .duration_since(std::time::UNIX_EPOCH)
                    .map(|d| d.as_secs() as i64)
                    .unwrap_or(0);
                let stamp = format_unix_as_amz_date(now_unix);
                let ext = if encrypt {
                    ENCRYPTED_BACKUP_FILE_EXTENSION
                } else {
                    BACKUP_FILE_EXTENSION
                };
                let default_name = format!("{BACKUP_FILE_PREFIX}{stamp}{ext}");
                let auto_sel = req
                    .payload
                    .get("autoSelectPathForTest")
                    .and_then(Value::as_str);
                match dlg_fn(&default_name, encrypt, auto_sel) {
                    Ok(Some(p)) => p,
                    Ok(None) => {
                        return Ok(json!({
                            "success": true,
                            "cancelled": true,
                            "snapshotName": "",
                            "filePath": "",
                            "path": "",
                            "bytesTransferred": 0,
                            "bytesWritten": 0,
                            "encrypted": encrypt,
                        }));
                    }
                    Err(err) => return Err(RpcError::new("EXPORT_DIALOG_FAILED", err)),
                }
            };

            if !is_safe_backup_local_path(&target_path) {
                return Err(RpcError::new(
                    "UNSAFE_EXPORT_PATH",
                    "export target path must be a safe local absolute path",
                ));
            }
            if let Some(parent) = target_path.parent() {
                let _ = fs::create_dir_all(parent);
            }
            atomic_write_str(&target_path, &wire)
                .map_err(|e| RpcError::new("EXPORT_WRITE_FAILED", e.to_string()))?;
            let path_str = target_path.display().to_string();
            let snapshot_name = target_path
                .file_name()
                .and_then(|s| s.to_str())
                .unwrap_or("backup.t3kpack")
                .to_string();
            Ok(json!({
                "success": true,
                "cancelled": false,
                "snapshotName": snapshot_name,
                "filePath": path_str,
                "path": path_str,
                "bytesTransferred": wire.len(),
                "bytesWritten": wire.len(),
                "encrypted": encrypt,
                "packageBytes": wire,
            }))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "backup.checkSyncStatus", move |req| {
            let draft = req.payload.get("draft");
            let passphrase = req
                .payload
                .get("passphrase")
                .and_then(Value::as_str)
                .unwrap_or_default();
            svc.check_sync_status_with_draft(draft, passphrase)
                .map_err(|e| RpcError::new("SYNC_STATUS_FAILED", e))
        })?;

        Ok(())
    }

    fn on_activate(&self) -> Result<(), String> {
        t3k_info!("[INFO] t3k-backup 模块已按需惰性激活");
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::time::{SystemTime, UNIX_EPOCH};
    use t3k_extension_sdk::{ModuleRegistry, RpcRequest};

    #[test]
    fn export_local_package_invokes_save_dialog_and_returns_aligned_fields_and_import_counts() {
        let nanos = SystemTime::now()
            .duration_since(UNIX_EPOCH)
            .unwrap()
            .as_nanos();
        let dir = std::env::temp_dir().join(format!("t3k_bkp_mod_{nanos}"));
        let data_dir = dir.join("data");
        let scripts_dir = data_dir.join("gestures").join("scripts");
        let todo_dir = data_dir.join("todo");
        fs::create_dir_all(&scripts_dir).unwrap();
        fs::create_dir_all(&todo_dir).unwrap();
        fs::write(scripts_dir.join("hello.lua"), "return 'ok'").unwrap();
        fs::write(
            todo_dir.join("todo.db.json"),
            r#"{"lists":[{"id":"l1","name":"Inbox"}],"tasks":[{"id":"t1","list_id":"l1","title":"Task 1"},{"id":"t2","list_id":"l1","title":"Task 2"}]}"#,
        )
        .unwrap();

        let cfg = Arc::new(ConfigStore::new());
        cfg.set_value("/general/theme", json!("dark")).unwrap();
        let svc = Arc::new(BackupService::new(Arc::clone(&cfg)));
        svc.set_data_dir(data_dir.clone());
        svc.set_config_file_path(data_dir.join("config").join("config.json"));

        // 1. Save dialog cancelled -> returns cancelled: true and writes nothing
        svc.set_export_save_dialog(Arc::new(|_, _, _| Ok(None)));
        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(BackupFeatureModule::new(Arc::clone(&svc))))
            .unwrap();
        let cancel_resp = reg.dispatch_rpc(&RpcRequest {
            method: "backup.exportLocalPackage".to_string(),
            trace_id: "bkp-cancel".to_string(),
            payload: json!({ "encrypt": false }),
        });
        assert!(cancel_resp.ok);
        let cancel_data = cancel_resp.data.unwrap();
        assert_eq!(cancel_data["cancelled"], json!(true));
        assert_eq!(cancel_data["bytesTransferred"], json!(0));

        // 2. Save dialog picks path -> writes package & returns snapshotName/filePath/bytesTransferred + compat
        let out_file = dir.join("exported.t3kpack");
        let out_file_clone = out_file.clone();
        svc.set_export_save_dialog(Arc::new(move |_, _, _| Ok(Some(out_file_clone.clone()))));
        let ok_resp = reg.dispatch_rpc(&RpcRequest {
            method: "backup.exportLocalPackage".to_string(),
            trace_id: "bkp-ok".to_string(),
            payload: json!({ "encrypt": false }),
        });
        assert!(ok_resp.ok);
        let ok_data = ok_resp.data.unwrap();
        assert_eq!(ok_data["cancelled"], json!(false));
        assert_eq!(ok_data["snapshotName"], json!("exported.t3kpack"));
        assert_eq!(ok_data["filePath"], json!(out_file.display().to_string()));
        assert_eq!(ok_data["path"], json!(out_file.display().to_string()));
        let bytes = ok_data["bytesTransferred"].as_u64().unwrap();
        assert!(bytes > 0);
        assert_eq!(ok_data["bytesWritten"], json!(bytes));
        assert!(out_file.is_file());

        // 3. Import back -> restoredGestureScripts / restoredTodoTasks / restoredClipboardItems match actual counts
        let import_res = svc.import_local_package(&out_file, "").unwrap();
        assert_eq!(import_res["restoredGestureScripts"], json!(1));
        assert_eq!(import_res["scriptsRestored"], json!(1));
        assert_eq!(import_res["restoredTodoTasks"], json!(2));
        assert_eq!(import_res["todoRestored"], json!(true));

        let _ = fs::remove_dir_all(&dir);
    }
}
