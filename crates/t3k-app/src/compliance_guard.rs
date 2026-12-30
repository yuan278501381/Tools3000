//! P1 企业级合规守护中枢 (`compliance_guard.rs`)。
//!
//! 集成能力：
//! 1. `t3k_config::PolicyOverrideEngine`（3 层 GPO：`HKLM > HKCU > config.json > Default`）与 `E_POLICY_LOCKED` 写入防护；
//! 2. `network.airgap_mode` 断网模式策略判定；
//! 3. `t3k_system::AuditLogger`（`data_dir/audit/audit.jsonl` 本地结构化审计日志，0 遥测外发）；
//! 4. `t3k_system::evaluate_sensitive_password_field`（实时同步 `InputContextBits::SENSITIVE_PASSWORD_FIELD` Bit 13 1ns 脱钩避让 + `ExcludeClipboardContentFromMonitorProcessing` 剪贴板敏感格式抑制）；
//! 5. `t3k_isolation::UipiHintThrottle`（检测管理员前景窗口 UIPI 跨特权拦截，按 `(session_id, target_exe)` 10 分钟节流提示）。

use std::path::Path;
use std::sync::{Arc, Mutex};

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};
use t3k_config::{ClipboardDlpPolicy, ConfigStore, ConfigWriteError, PolicyOverrideEngine};
use t3k_extension_sdk::RpcRequest;
use t3k_hooks::{InputArbitrator, input_context_bits};
use t3k_ipc::MessageBridge;
use t3k_isolation::{
    UipiHintThrottle, detect_uipi_interception_for_pid, probe_current_session_identity,
};
use t3k_logging::{t3k_info, t3k_warn};
use t3k_protocol::is_gui_only_config_pointer;
use t3k_system::{
    AuditLogger, SensitiveFieldContext, SensitiveFieldReason, SensitiveFieldVerdict,
    evaluate_sensitive_password_field, probe_foreground_sensitive_context,
};
use windows::Win32::Foundation::{CloseHandle, HANDLE};
use windows::Win32::System::Threading::{
    OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION, QueryFullProcessImageNameW,
};
use windows::Win32::UI::WindowsAndMessaging::{GetForegroundWindow, GetWindowThreadProcessId};
use windows::core::PWSTR;

const EXCLUDE_CLIPBOARD_MONITOR_FORMAT_NAME: &str = "ExcludeClipboardContentFromMonitorProcessing";

#[cfg(windows)]
#[link(name = "user32")]
unsafe extern "system" {
    fn RegisterClipboardFormatW(lpszFormat: *const u16) -> u32;
    fn IsClipboardFormatAvailable(format: u32) -> i32;
}

/// 敏感密码区域同步快照。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SensitiveGuardSyncOutcome {
    pub is_sensitive: bool,
    pub reason: SensitiveFieldReason,
    pub changed: bool,
}

/// UIPI 拦截提示评估回执。
#[derive(Debug, Clone, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct UipiHintEvaluation {
    pub blocked_by_uipi: bool,
    pub should_notify_user: bool,
    pub target_pid: u32,
    pub target_exe: String,
    pub session_id: u32,
}

/// P1 运行期企业合规与隐私保护门卫。
pub struct ComplianceGuard {
    policy_engine: Mutex<PolicyOverrideEngine>,
    audit_logger: Option<Arc<AuditLogger>>,
    uipi_throttle: Mutex<UipiHintThrottle>,
    session_id: u32,
    exclude_clipboard_fmt_id: u32,
}

impl ComplianceGuard {
    /// 生产环境构造：加载 Windows 3 层 GPO 注册表并打开 `data_dir/audit/audit.jsonl`。
    pub fn open(data_dir: Option<&Path>, probe_mode: bool) -> Self {
        let policy_engine = PolicyOverrideEngine::from_windows_registry();
        let audit_logger = if probe_mode {
            None
        } else if let Some(dir) = data_dir {
            match AuditLogger::for_data_dir(dir) {
                Ok(logger) => Some(Arc::new(logger)),
                Err(err) => {
                    t3k_warn!("打开合规审计日志失败，将以无持久化模式继续: {err}");
                    None
                }
            }
        } else {
            None
        };

        let session_id = probe_current_session_identity()
            .map(|id| id.session_id)
            .unwrap_or(0);

        let exclude_clipboard_fmt_id = register_exclude_clipboard_format();

        Self {
            policy_engine: Mutex::new(policy_engine),
            audit_logger,
            uipi_throttle: Mutex::new(UipiHintThrottle::default()),
            session_id,
            exclude_clipboard_fmt_id,
        }
    }

    /// 依赖注入构造器（供 100% 离线确定性单元测试使用）。
    pub fn with_policy_and_audit(
        policy_engine: PolicyOverrideEngine,
        audit_logger: Option<Arc<AuditLogger>>,
        session_id: u32,
    ) -> Self {
        Self {
            policy_engine: Mutex::new(policy_engine),
            audit_logger,
            uipi_throttle: Mutex::new(UipiHintThrottle::default()),
            session_id,
            exclude_clipboard_fmt_id: 0,
        }
    }

    /// 从 Windows 注册表刷新 3 层 GPO/MDM 策略覆盖链。
    pub fn reload_gpo_policies(&self) {
        let fresh = PolicyOverrideEngine::from_windows_registry();
        *self.policy_engine.lock().unwrap_or_else(|p| p.into_inner()) = fresh;
    }

    /// 判断配置指针是否被 HKLM / HKCU GPO 锁定。
    pub fn is_policy_locked(&self, pointer: &str) -> bool {
        self.policy_engine
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .is_policy_locked(pointer)
    }

    /// 校验配置指针写入是否受 GPO 锁阻断（返回 `E_POLICY_LOCKED`）。
    pub fn check_write_pointer(&self, pointer: &str) -> Result<(), ConfigWriteError> {
        self.policy_engine
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .check_write_pointer(pointer)
    }

    /// 校验 RFC 7396 `merge_patch` 是否命中任意 GPO 锁。
    pub fn check_merge_patch(&self, patch: &Value) -> Result<(), ConfigWriteError> {
        self.policy_engine
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .check_merge_patch(patch)
    }

    /// 返回全部被策略锁定的指针列表。
    pub fn locked_pointers(&self) -> Vec<String> {
        self.policy_engine
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .locked_pointers()
    }

    /// 判断断网模式 `network.airgapMode` 是否启用（GPO > ConfigStore > false）。
    pub fn is_airgap_mode_enabled(&self, store: &ConfigStore) -> bool {
        let ptr = t3k_config::airgap_mode_pointer();
        if let Some(val) = self
            .policy_engine
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .resolve_policy_value(ptr)
            && let Some(b) = val.as_bool()
        {
            return b;
        }
        store.is_airgap_mode_enabled()
    }

    /// 读取生效的剪贴板 DLP/TTL 策略（支持 GPO 优先覆盖）。
    pub fn effective_clipboard_dlp_policy(&self, store: &ConfigStore) -> ClipboardDlpPolicy {
        let mut pol = store.clipboard_dlp_policy();
        let (p_disable, p_ttl, p_no_sync) = t3k_config::clipboard_dlp_pointers();
        let guard = self.policy_engine.lock().unwrap_or_else(|p| p.into_inner());
        if let Some(b) = guard.resolve_policy_value(p_disable).and_then(Value::as_bool) {
            pol.disable_persistence = b;
        }
        if let Some(secs) = guard.resolve_policy_value(p_ttl).and_then(Value::as_u64) {
            pol.ttl_seconds = secs;
        }
        if let Some(b) = guard.resolve_policy_value(p_no_sync).and_then(Value::as_bool) {
            pol.disable_remote_sync = b;
        }
        pol
    }

    /// 写入本地结构化 JSONL 合规审计日志 (`data_dir/audit/audit.jsonl`)。
    pub fn record_audit(
        &self,
        action: impl Into<String>,
        target: impl Into<String>,
        outcome: impl Into<String>,
        policy_tier: impl Into<String>,
    ) {
        if let Some(ref logger) = self.audit_logger
            && let Err(err) = logger.record_event(action, target, outcome, policy_tier)
        {
            t3k_warn!("写入审计日志失败: {err}");
        }
    }

    /// 纯上下文评估敏感密码窗，并立即原子更新 `InputArbitrator` Bit 13 (`SENSITIVE_PASSWORD_FIELD`)。
    pub fn sync_sensitive_password_context(
        &self,
        ctx: &SensitiveFieldContext,
        arbitrator: &InputArbitrator,
    ) -> SensitiveGuardSyncOutcome {
        let verdict: SensitiveFieldVerdict = evaluate_sensitive_password_field(ctx);
        let was_sensitive = arbitrator.is_sensitive_password_field();
        if was_sensitive != verdict.is_sensitive {
            arbitrator.set_context_bit(
                input_context_bits::SENSITIVE_PASSWORD_FIELD,
                verdict.is_sensitive,
            );
            if verdict.is_sensitive {
                t3k_info!(
                    "检测到敏感密码区域 ({:?})，已触发 Bit 13 1ns 脱钩避让",
                    verdict.reason
                );
            }
        }
        SensitiveGuardSyncOutcome {
            is_sensitive: verdict.is_sensitive,
            reason: verdict.reason,
            changed: was_sensitive != verdict.is_sensitive,
        }
    }

    /// 实机探测当前前景窗口是否属于密码管理器 / 安全桌面 / UIA 密码框并同步 Bit 13。
    pub fn poll_foreground_sensitive_guard(
        &self,
        arbitrator: &InputArbitrator,
        uia_is_password: bool,
    ) -> SensitiveGuardSyncOutcome {
        let ctx = probe_foreground_sensitive_context(uia_is_password);
        self.sync_sensitive_password_context(&ctx, arbitrator)
    }

    /// 检查当前系统剪贴板是否包含 Windows 标准敏感排除格式 `ExcludeClipboardContentFromMonitorProcessing`。
    pub fn has_clipboard_monitor_exclusion_format(&self) -> bool {
        #[cfg(windows)]
        {
            if self.exclude_clipboard_fmt_id == 0 {
                return false;
            }
            unsafe { IsClipboardFormatAvailable(self.exclude_clipboard_fmt_id) != 0 }
        }
        #[cfg(not(windows))]
        {
            false
        }
    }

    /// 判断本次剪贴板更新是否应被隐私/企业 DLP 彻底拦截静默（Bit 13 密码框 / 系统排除格式 / DLP 禁落盘）。
    pub fn should_suppress_clipboard_capture(
        &self,
        arbitrator: &InputArbitrator,
        store: &ConfigStore,
    ) -> bool {
        if arbitrator.is_sensitive_password_field() {
            return true;
        }
        if self.has_clipboard_monitor_exclusion_format() {
            return true;
        }
        self.effective_clipboard_dlp_policy(store).disable_persistence
    }

    /// 同步 UIPI 永久关闭开关。
    pub fn set_uipi_hint_permanently_dismissed(&self, dismissed: bool) {
        self.uipi_throttle
            .lock()
            .unwrap_or_else(|p| p.into_inner())
            .set_permanently_dismissed(dismissed);
    }

    /// 纯逻辑/节流评估指定目标进程是否受 UIPI 拦截且通过 10 分钟 `(session_id, target_exe)` 冷却门禁。
    pub fn evaluate_uipi_hint_decision(
        &self,
        target_pid: u32,
        target_exe: &str,
        uipi_blocked: bool,
        now_ms: u64,
    ) -> UipiHintEvaluation {
        let should_notify_user = if uipi_blocked {
            self.uipi_throttle
                .lock()
                .unwrap_or_else(|p| p.into_inner())
                .try_acquire_hint(self.session_id, target_exe, now_ms)
        } else {
            false
        };
        UipiHintEvaluation {
            blocked_by_uipi: uipi_blocked,
            should_notify_user,
            target_pid,
            target_exe: target_exe.to_string(),
            session_id: self.session_id,
        }
    }

    /// 实机探测当前前景窗口是否触发 UIPI 跨特权拦截，并执行 10 分钟节流裁决。
    pub fn evaluate_foreground_uipi(&self, now_ms: u64) -> Option<UipiHintEvaluation> {
        let (pid, exe) = probe_foreground_pid_and_exe()?;
        let blocked = detect_uipi_interception_for_pid(pid);
        let eval = self.evaluate_uipi_hint_decision(pid, &exe, blocked, now_ms);
        if eval.should_notify_user {
            self.record_audit("uipi.blocked_hint", &exe, "notified", "L1");
        }
        Some(eval)
    }
}

fn register_exclude_clipboard_format() -> u32 {
    #[cfg(windows)]
    {
        let wide: Vec<u16> = EXCLUDE_CLIPBOARD_MONITOR_FORMAT_NAME
            .encode_utf16()
            .chain(std::iter::once(0))
            .collect();
        unsafe { RegisterClipboardFormatW(wide.as_ptr()) }
    }
    #[cfg(not(windows))]
    {
        0
    }
}

fn probe_foreground_pid_and_exe() -> Option<(u32, String)> {
    let hwnd = unsafe { GetForegroundWindow() };
    if hwnd.0.is_null() {
        return None;
    }
    let mut pid: u32 = 0;
    unsafe {
        GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 {
        return None;
    }
    let proc_h = unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }.ok()?;
    struct OwnedHandle(HANDLE);
    impl Drop for OwnedHandle {
        fn drop(&mut self) {
            if !self.0.is_invalid() && !self.0.0.is_null() {
                unsafe {
                    let _ = CloseHandle(self.0);
                }
            }
        }
    }
    let owned = OwnedHandle(proc_h);
    let mut buf = [0u16; 512];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(owned.0, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
            .is_ok()
    };
    if !ok || len == 0 {
        return Some((pid, format!("pid_{pid}")));
    }
    let full = String::from_utf16_lossy(&buf[..len as usize]);
    let base = full.rsplit(['\\', '/']).next().unwrap_or(&full).to_string();
    Some((pid, base))
}

pub(crate) fn find_gui_only_pointer_in_patch(base_pointer: &str, value: &Value) -> Option<String> {
    if !base_pointer.is_empty() && is_gui_only_config_pointer(base_pointer) {
        return Some(base_pointer.to_string());
    }
    if let Some(obj) = value.as_object() {
        for (k, v) in obj {
            let child_ptr = if base_pointer.is_empty() || base_pointer == "/" {
                format!("/{k}")
            } else {
                format!("{base_pointer}/{k}")
            };
            if is_gui_only_config_pointer(&child_ptr) {
                return Some(child_ptr);
            }
            if let Some(found) = find_gui_only_pointer_in_patch(&child_ptr, v) {
                return Some(found);
            }
        }
    }
    None
}

fn is_sensitive_key_name(key: &str) -> bool {
    let lower = key.trim().to_ascii_lowercase();
    lower.contains("apikey")
        || lower.contains("api_key")
        || lower.contains("secret")
        || lower.contains("token")
        || lower.contains("password")
        || lower.contains("passphrase")
}

fn is_sensitive_secret_value(s: &str) -> bool {
    let trimmed = s.trim();
    trimmed.starts_with("sk-")
        || trimmed.starts_with("AKIA")
        || trimmed.starts_with("Bearer ")
        || trimmed.starts_with("__dpapi_v1__:")
}

pub(crate) fn redact_sensitive_json_inplace(value: &mut Value) {
    match value {
        Value::Object(map) => {
            for (k, v) in map.iter_mut() {
                if is_sensitive_key_name(k) {
                    let is_empty_str = matches!(v, Value::String(s) if s.is_empty());
                    if !v.is_null() && !is_empty_str {
                        *v = Value::String("[REDACTED]".to_string());
                        continue;
                    }
                }
                redact_sensitive_json_inplace(v);
            }
        }
        Value::Array(arr) => {
            for item in arr.iter_mut() {
                redact_sensitive_json_inplace(item);
            }
        }
        Value::String(s) if is_sensitive_secret_value(s) => {
            *s = "[REDACTED]".to_string();
        }
        _ => {}
    }
}

fn infer_update_settings_domain_pointer(method: &str) -> Option<&'static str> {
    match method {
        "general.updateSettings" | "general.updateAutoThemeSettings" => Some("/general"),
        "general.updateFileManagerConfig" => Some("/general/fileManager"),
        "system.updateShellMenuConfig" => Some("/general/shellMenu"),
        "ocr.updateSettings" => Some("/ocr"),
        "capture.updateSettings" => Some("/capture"),
        "hotkey.updateSettings" => Some("/hotkeys"),
        "remote.updateSettings" => Some("/remote_boost"),
        "windowManager.updateSettings" => Some("/windowManager"),
        "picasaViewer.updateSettings" => Some("/picasa_viewer"),
        "translate.updateSettings" => Some("/translate"),
        "clipboard.updateSettings" => Some("/clipboard"),
        "search.updateSettings" => Some("/search"),
        "backup.updateSettings" => Some("/backup"),
        "gesture.updateSettings" => Some("/gesture"),
        "hotcorner.updateSettings" => Some("/gesture/hotCorners"),
        "keycast.updateSettings" => Some("/keycast"),
        "textExpander.updateSettings" => Some("/textExpander"),
        "quicklook.updateSettings" => Some("/quickLook"),
        "stats.updateSettings" => Some("/stats"),
        _ => None,
    }
}

fn gui_only_reject_bytes(compliance: &ComplianceGuard, action: &str, ptr: &str) -> Vec<u8> {
    compliance.record_audit(action, ptr, "E_GUI_ONLY_PROTECTED", "L2");
    serde_json::to_vec(&json!({
        "ok": false,
        "errorCode": "E_GUI_ONLY_PROTECTED",
        "pointer": ptr,
        "error": format!("E_GUI_ONLY_PROTECTED: '{ptr}' can only be modified via GUI"),
    }))
    .unwrap_or_default()
}

fn policy_locked_reject_bytes(compliance: &ComplianceGuard, action: &str, ptr: &str, err_msg: String) -> Vec<u8> {
    compliance.record_audit(action, ptr, "E_POLICY_LOCKED", "L2");
    serde_json::to_vec(&json!({
        "ok": false,
        "errorCode": "E_POLICY_LOCKED",
        "error": err_msg,
    }))
    .unwrap_or_default()
}

pub(crate) fn handle_cli_pipe_request_bytes(
    bridge: &MessageBridge,
    compliance: &ComplianceGuard,
    config_store: &ConfigStore,
    raw: &[u8],
) -> Vec<u8> {
    let Ok(val) = serde_json::from_slice::<Value>(raw) else {
        return br#"{"ok":false,"errorCode":"E_INVALID_PARAMS"}"#.to_vec();
    };
    let method = val
        .get("method")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let trace_id = val
        .get("traceId")
        .and_then(Value::as_str)
        .map(str::to_string)
        .unwrap_or_else(|| t3k_logging::TraceId::generate().as_str().to_string());
    let mut payload = val
        .get("payload")
        .or_else(|| val.get("params"))
        .cloned()
        .unwrap_or_else(|| json!({}));

    if matches!(method.as_str(), "workflow.approveDraft" | "workflow.rejectDraft") {
        return gui_only_reject_bytes(compliance, &format!("cli.{method}"), &method);
    }

    if method == "config.set" {
        if let Some(ptr) = payload
            .get("pointer")
            .or_else(|| payload.get("key"))
            .and_then(Value::as_str)
        {
            if is_gui_only_config_pointer(ptr) {
                return gui_only_reject_bytes(compliance, "cli.config.set", ptr);
            }
            if let Some(v) = payload.get("value")
                && let Some(locked_ptr) = find_gui_only_pointer_in_patch(ptr, v)
            {
                return gui_only_reject_bytes(compliance, "cli.config.set", &locked_ptr);
            }
            if let Err(err) = compliance.check_write_pointer(ptr) {
                return policy_locked_reject_bytes(compliance, "cli.config.write", ptr, err.to_string());
            }
        }
    } else if method == "config.patch" {
        let patch_val = payload.get("patch").unwrap_or(&payload);
        if let Some(locked_ptr) = find_gui_only_pointer_in_patch("", patch_val) {
            return gui_only_reject_bytes(compliance, "cli.config.patch", &locked_ptr);
        }
        if let Err(err) = compliance.check_merge_patch(patch_val) {
            return policy_locked_reject_bytes(compliance, "cli.config.patch", "*", err.to_string());
        }
    } else if method == "config.import" {
        let patch_opt = payload.get("data").or_else(|| payload.get("config")).or_else(|| payload.get("patch"));
        if let Some(patch_val) = patch_opt {
            if let Some(locked_ptr) = find_gui_only_pointer_in_patch("", patch_val) {
                return gui_only_reject_bytes(compliance, "cli.config.import", &locked_ptr);
            }
            if let Err(err) = compliance.check_merge_patch(patch_val) {
                return policy_locked_reject_bytes(compliance, "cli.config.import", "*", err.to_string());
            }
        } else if let Some(path) = payload.get("path").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty())
            && let Ok(raw_file) = std::fs::read_to_string(path)
            && let Ok(parsed) = serde_json::from_str::<Value>(&raw_file)
        {
            if let Some(locked_ptr) = find_gui_only_pointer_in_patch("", &parsed) {
                return gui_only_reject_bytes(compliance, "cli.config.import", &locked_ptr);
            }
            if let Err(err) = compliance.check_merge_patch(&parsed) {
                return policy_locked_reject_bytes(compliance, "cli.config.import", "*", err.to_string());
            }
        }
    } else if method == "config.reset" {
        let domain = payload.get("domain").and_then(Value::as_str).map(str::trim).unwrap_or("");
        let ptr = if domain.is_empty() || domain == "/" {
            "/"
        } else if domain.starts_with('/') {
            domain
        } else {
            // 仅校验标准化后的域路径
            ""
        };
        let norm_ptr = if ptr.is_empty() { format!("/{domain}") } else { ptr.to_string() };
        if norm_ptr == "/" || is_gui_only_config_pointer(&norm_ptr) {
            return gui_only_reject_bytes(compliance, "cli.config.reset", &norm_ptr);
        }
        if let Err(err) = compliance.check_write_pointer(&norm_ptr) {
            return policy_locked_reject_bytes(compliance, "cli.config.reset", &norm_ptr, err.to_string());
        }
    } else if method == "hotkey.rebind" {
        let name = payload
            .get("name")
            .or_else(|| payload.get("id"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if !name.is_empty() {
            let ptr = format!("/hotkeys/{name}");
            if is_gui_only_config_pointer(&ptr) {
                return gui_only_reject_bytes(compliance, "cli.hotkey.rebind", &ptr);
            }
        }
    } else if method == "plugins.setEnabled" {
        let id = payload
            .get("id")
            .or_else(|| payload.get("pluginId"))
            .and_then(Value::as_str)
            .unwrap_or("");
        if !id.is_empty() {
            let ptr = format!("/plugins/{id}/enabled");
            if is_gui_only_config_pointer(&ptr) {
                return gui_only_reject_bytes(compliance, "cli.plugins.setEnabled", &ptr);
            }
        }
    } else if infer_update_settings_domain_pointer(&method).is_some()
        || method.ends_with(".updateSettings")
    {
        let domain_ptr = infer_update_settings_domain_pointer(&method).unwrap_or_else(|| {
            let prefix = method.split('.').next().unwrap_or("");
            match prefix {
                "mcp" => "/mcp",
                "security" => "/security",
                "externalApi" => "/externalApi",
                "network" => "/network",
                "privacy" => "/privacy",
                "policy" => "/policy",
                "audit" => "/audit",
                _ => "/",
            }
        });
        if domain_ptr != "/"
            && let Some(locked_ptr) = find_gui_only_pointer_in_patch(domain_ptr, &payload)
        {
            return gui_only_reject_bytes(compliance, &format!("cli.{method}"), &locked_ptr);
        }
        let wrapped = if domain_ptr == "/" {
            payload.clone()
        } else {
            let root_key = domain_ptr.trim_start_matches('/').split('/').next().unwrap_or("");
            if root_key.is_empty() {
                payload.clone()
            } else {
                json!({ root_key: payload })
            }
        };
        if let Err(err) = compliance.check_merge_patch(&wrapped) {
            return policy_locked_reject_bytes(compliance, &format!("cli.{method}"), domain_ptr, err.to_string());
        }
    }

    if method == "workflow.execute" {
        if !payload.is_object() {
            payload = json!({});
        }
        if let Some(obj) = payload.as_object_mut() {
            obj.insert("externalChannel".to_string(), json!(true));
        }
    }

    if compliance.is_airgap_mode_enabled(config_store)
        && matches!(
            method.as_str(),
            "app.checkForUpdates" | "app.downloadUpdate" | "backup.syncNow" | "feedback.submit"
        )
    {
        compliance.record_audit("cli.airgap.block", &method, "E_AIRGAP_BLOCKED", "L0");
        return br#"{"ok":false,"errorCode":"E_AIRGAP_BLOCKED","error":"E_AIRGAP_BLOCKED: blocked by airgap mode"}"#.to_vec();
    }

    let queried_pointer = if method == "config.get" {
        payload
            .get("pointer")
            .or_else(|| payload.get("key"))
            .and_then(Value::as_str)
            .map(str::to_string)
    } else {
        None
    };

    let mut resp = bridge.dispatch_sync(RpcRequest {
        method: method.clone(),
        trace_id,
        payload,
    });
    compliance.record_audit(
        "cli.rpc",
        &method,
        if resp.ok { "ok" } else { "err" },
        "L0",
    );
    if !resp.ok {
        let err_code = resp
            .error
            .as_ref()
            .map(|e| e.code.as_str())
            .unwrap_or("E_TRANSPORT_IO");
        let err_msg = resp
            .error
            .as_ref()
            .map(|e| e.message.as_str())
            .unwrap_or("rpc dispatch failed");
        return serde_json::to_vec(&json!({
            "ok": false,
            "traceId": resp.trace_id,
            "errorCode": err_code,
            "error": err_msg,
        }))
        .unwrap_or_else(|_| br#"{"ok":false,"errorCode":"E_TRANSPORT_IO"}"#.to_vec());
    }

    let should_redact = matches!(
        method.as_str(),
        "config.get" | "config.getAll" | "config.export" | "ocr.getStatus"
    ) || method.ends_with(".getSettings")
        || method.ends_with(".getConfig");
    if should_redact && let Some(ref mut data) = resp.data {
        if let Some(ref ptr) = queried_pointer
            && ptr.split('/').any(is_sensitive_key_name)
        {
            if let Some(v) = data.get_mut("value")
                && !v.is_null()
            {
                let empty_str = matches!(v, Value::String(s) if s.is_empty());
                if !empty_str {
                    *v = Value::String("[REDACTED]".to_string());
                }
            } else if matches!(data, Value::String(s) if !s.is_empty()) {
                *data = Value::String("[REDACTED]".to_string());
            }
        }
        redact_sensitive_json_inplace(data);
    }

    serde_json::to_vec(&resp).unwrap_or_else(|_| br#"{"ok":false,"errorCode":"E_TRANSPORT_IO"}"#.to_vec())
}

#[cfg(test)]
mod tests {
    use std::collections::BTreeMap;

    use serde_json::json;

    use super::*;

    #[test]
    fn gpo_policy_locks_airgap_and_audit_jsonl_integrate() {
        let mut machine = BTreeMap::new();
        machine.insert("/network/airgapMode".to_string(), json!(true));
        machine.insert("/clipboard/dlp/disablePersistence".to_string(), json!(true));
        let engine = PolicyOverrideEngine::from_layers(machine, BTreeMap::new());

        let dir = std::env::temp_dir().join(format!("t3k_comp_guard_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let logger = Arc::new(AuditLogger::for_data_dir(&dir).unwrap());
        let guard = ComplianceGuard::with_policy_and_audit(engine, Some(Arc::clone(&logger)), 1);

        let store = ConfigStore::new();
        assert!(guard.is_policy_locked("/network/airgapMode"));
        assert!(guard.is_airgap_mode_enabled(&store));
        assert!(guard.effective_clipboard_dlp_policy(&store).disable_persistence);
        assert_eq!(
            guard.check_write_pointer("/network/airgapMode").unwrap_err().error_code(),
            "E_POLICY_LOCKED"
        );

        guard.record_audit("config.write", "/network/airgapMode", "denied", "L2");
        let content = std::fs::read_to_string(logger.log_path()).unwrap();
        assert!(content.contains("\"E_POLICY_LOCKED\"") || content.contains("\"denied\""));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn sensitive_password_field_syncs_bit_13_and_suppresses_clipboard_while_uipi_throttles() {
        let guard = ComplianceGuard::with_policy_and_audit(
            PolicyOverrideEngine::default(),
            None,
            7,
        );
        let arb = InputArbitrator::default();
        let store = ConfigStore::new();

        assert!(!arb.is_sensitive_password_field());
        assert!(!guard.should_suppress_clipboard_capture(&arb, &store));

        // 切入 KeePassXC -> 置位 Bit 13 并抑制剪贴板采集
        let out = guard.sync_sensitive_password_context(
            &SensitiveFieldContext {
                process_name: Some("KeePassXC.exe".to_string()),
                ..Default::default()
            },
            &arb,
        );
        assert!(out.is_sensitive && out.changed);
        assert!(arb.is_sensitive_password_field());
        assert!(guard.should_suppress_clipboard_capture(&arb, &store));

        // 切回 Notepad -> 清除 Bit 13
        let out2 = guard.sync_sensitive_password_context(
            &SensitiveFieldContext {
                process_name: Some("notepad.exe".to_string()),
                ..Default::default()
            },
            &arb,
        );
        assert!(!out2.is_sensitive && out2.changed);
        assert!(!arb.is_sensitive_password_field());

        // UIPI 10 分钟按 (session_id, target_exe) 节流
        let e1 = guard.evaluate_uipi_hint_decision(500, r"C:\Windows\System32\Taskmgr.exe", true, 1_000);
        assert!(e1.blocked_by_uipi && e1.should_notify_user);
        let e2 = guard.evaluate_uipi_hint_decision(500, "taskmgr.exe", true, 120_000);
        assert!(e2.blocked_by_uipi && !e2.should_notify_user);
        let e3 = guard.evaluate_uipi_hint_decision(500, "taskmgr.exe", true, 602_000);
        assert!(e3.blocked_by_uipi && e3.should_notify_user);
    }

    #[test]
    fn cli_control_pipe_enforces_gui_only_and_l3_approval_gates() {
        let dir = std::env::temp_dir().join(format!("t3k_cli_gate_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();
        let cfg = ConfigStore::new();
        let comp = ComplianceGuard::open(Some(&dir), true);
        let br = MessageBridge::new();

        // 1. config.set / config.patch / general.updateSettings 写入 gui_only 路径必须被拒 E_GUI_ONLY_PROTECTED
        let r1: Value = serde_json::from_slice(&handle_cli_pipe_request_bytes(
            &br,
            &comp,
            &cfg,
            br#"{"method":"config.set","payload":{"pointer":"/security/apiKey","value":"abc"}}"#,
        ))
        .unwrap();
        assert_eq!(r1["ok"], json!(false));
        assert_eq!(r1["errorCode"], json!("E_GUI_ONLY_PROTECTED"));

        let r2: Value = serde_json::from_slice(&handle_cli_pipe_request_bytes(
            &br,
            &comp,
            &cfg,
            br#"{"method":"config.patch","payload":{"patch":{"network":{"airgapMode":true}}}}"#,
        ))
        .unwrap();
        assert_eq!(r2["ok"], json!(false));
        assert_eq!(r2["errorCode"], json!("E_GUI_ONLY_PROTECTED"));

        let r3: Value = serde_json::from_slice(&handle_cli_pipe_request_bytes(
            &br,
            &comp,
            &cfg,
            br#"{"method":"general.updateSettings","payload":{"autoThemeSystemRegistryConfirmed":true}}"#,
        ))
        .unwrap();
        assert_eq!(r3["ok"], json!(false));
        assert_eq!(r3["errorCode"], json!("E_GUI_ONLY_PROTECTED"));

        // 2. 外部管道 workflow.execute 必须自动注入 externalChannel=true 并触发未审批拦截
        let actions_mod = t3k_actions::ActionsFeatureModule::new(
            Arc::new(t3k_actions::BuiltinCommandBus::new()),
            Arc::new(t3k_actions::ActionPipelineEngine::new(Arc::new(ConfigStore::new()))),
        )
        .with_l3_approval_verifier(Arc::new(|_, _| {
            Err("E_APPROVAL_REQUIRED: unit test rejection".to_string())
        }));
        let _ = br.register_module(Box::new(actions_mod));
        let r4: Value = serde_json::from_slice(&handle_cli_pipe_request_bytes(
            &br,
            &comp,
            &cfg,
            br#"{"method":"workflow.execute","payload":{"id":"demo-wf"}}"#,
        ))
        .unwrap();
        assert_eq!(r4["ok"], json!(false));
        assert_eq!(r4["errorCode"], json!("E_APPROVAL_REQUIRED"));

        // 3. params 别名 + config.import/reset/updateAutoThemeSettings/ocr.updateSettings/workflow.approveDraft 全拦截
        for bad_req in [
            r#"{"method":"config.patch","params":{"network":{"airgapMode":true}}}"#,
            r#"{"method":"config.import","payload":{"config":{"mcp":{"l1ClipboardEnabled":true}}}}"#,
            r#"{"method":"config.reset","payload":{"domain":"/mcp"}}"#,
            r#"{"method":"config.reset","payload":{"domain":"/"}}"#,
            r#"{"method":"general.updateAutoThemeSettings","payload":{"autoThemeSystemRegistryConfirmed":true}}"#,
            r#"{"method":"ocr.updateSettings","payload":{"apiKey":"sk-abc"}}"#,
            r#"{"method":"workflow.approveDraft","payload":{"draftId":"d-1"}}"#,
            r#"{"method":"workflow.rejectDraft","payload":{"draftId":"d-1"}}"#,
        ] {
            let res: Value = serde_json::from_slice(&handle_cli_pipe_request_bytes(
                &br,
                &comp,
                &cfg,
                bad_req.as_bytes(),
            ))
            .unwrap();
            assert_eq!(res["ok"], json!(false), "expected reject for {bad_req}");
            assert_eq!(res["errorCode"], json!("E_GUI_ONLY_PROTECTED"), "expected E_GUI_ONLY_PROTECTED for {bad_req}");
        }

        // 4. config.get / *.getSettings / config.export 返回外管道时必须脱敏明文 Key 与前缀密文
        let cfg = Arc::new(cfg);
        let _ = cfg.set_value("/translate/openaiApiKey", json!("sk-secret-test-key-123456"));
        let _ = br.register_fn("test", "config.get", {
            let cfg_c = Arc::clone(&cfg);
            move |req| {
                let p = req.payload.get("pointer").and_then(Value::as_str).unwrap_or("/");
                Ok(json!({ "pointer": p, "value": cfg_c.get_value(p).unwrap_or(Value::Null) }))
            }
        });
        let _ = br.register_fn("test", "translate.getSettings", {
            let cfg_c = Arc::clone(&cfg);
            move |_| Ok(cfg_c.get_value("/translate").unwrap_or_else(|| json!({})))
        });
        let _ = br.register_fn("test", "config.export", {
            let cfg_c = Arc::clone(&cfg);
            move |_| Ok(json!({ "success": true, "config": cfg_c.snapshot() }))
        });
        let g1: Value = serde_json::from_slice(&handle_cli_pipe_request_bytes(
            &br,
            &comp,
            &cfg,
            br#"{"method":"config.get","params":{"pointer":"/translate/openaiApiKey"}}"#,
        ))
        .unwrap();
        assert_eq!(g1["ok"], json!(true));
        assert_eq!(g1["data"]["value"], json!("[REDACTED]"));

        let g2: Value = serde_json::from_slice(&handle_cli_pipe_request_bytes(
            &br,
            &comp,
            &cfg,
            br#"{"method":"translate.getSettings","params":{}}"#,
        ))
        .unwrap();
        assert_eq!(g2["data"]["openaiApiKey"], json!("[REDACTED]"));

        let g3: Value = serde_json::from_slice(&handle_cli_pipe_request_bytes(
            &br,
            &comp,
            &cfg,
            br#"{"method":"config.export","payload":{}}"#,
        ))
        .unwrap();
        assert_eq!(g3["data"]["config"]["translate"]["openaiApiKey"], json!("[REDACTED]"));

        let _ = std::fs::remove_dir_all(&dir);
    }
}
