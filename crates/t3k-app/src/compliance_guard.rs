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
use t3k_protocol::security::is_gui_only_or_ancestor_pointer;
use t3k_protocol::{filter_l1_sensitive_entry, is_gui_only_config_pointer};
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
    let clean_base = base_pointer.trim().trim_end_matches('/');
    if !clean_base.is_empty() {
        let hit = if value.is_object() {
            is_gui_only_config_pointer(clean_base)
        } else {
            is_gui_only_or_ancestor_pointer(clean_base)
        };
        if hit {
            return Some(clean_base.to_string());
        }
    } else if !value.is_object() {
        return Some("/".to_string());
    }
    if let Some(obj) = value.as_object() {
        for (k, v) in obj {
            let child_ptr = if clean_base.is_empty() {
                format!("/{k}")
            } else if clean_base.starts_with('/') {
                format!("{clean_base}/{k}")
            } else {
                format!("/{clean_base}/{k}")
            };
            let hit = if v.is_object() {
                is_gui_only_config_pointer(&child_ptr)
            } else {
                is_gui_only_or_ancestor_pointer(&child_ptr)
            };
            if hit {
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
        "recording.updateSettings" => Some("/recording"),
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
        "quicklook.updateSettings" => Some("/quicklook"),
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

/// CLI/MCP 控制管道唯一允许放行的服务端 RPC 白名单（未列入一律在 `dispatch_sync` 前拒绝）。
const CLI_CONTROL_PIPE_METHOD_WHITELIST: &[&str] = &[
    "config.get",
    "config.getAll",
    "config.export",
    "config.set",
    "config.patch",
    "config.update",
    "config.import",
    "config.reset",
    "config.rollback",
    "system.getRuntimeCapabilities",
    "history.getAll",
    "clipboard.queryItems",
    "ocr.getStatus",
    "ocr.recognizeImageFile",
    "capture.getSettings",
    "capture.triggerScreenshot",
    "capture.pasteAsPin",
    "capture.toggleRecording",
    "window.getOpenWindows",
    "windowManager.getMonitors",
    "windowManager.getRuntimeStats",
    "windowManager.execAction",
    "hotkey.rebind",
    "plugins.setEnabled",
    "workflow.proposeDraft",
    "workflow.approvalStatus",
    "workflow.getApprovalStatus",
    "workflow.execute",
    "translate.getSettings",
    "general.updateSettings",
    "general.updateAutoThemeSettings",
    "ocr.updateSettings",
];

fn policy_locked_reject_bytes(compliance: &ComplianceGuard, action: &str, ptr: &str, err_msg: String) -> Vec<u8> {
    compliance.record_audit(action, ptr, "E_POLICY_LOCKED", "L2");
    serde_json::to_vec(&json!({
        "ok": false,
        "errorCode": "E_POLICY_LOCKED",
        "error": err_msg,
    }))
    .unwrap_or_default()
}

fn cli_method_forbidden_reject_bytes(compliance: &ComplianceGuard, method: &str) -> Vec<u8> {
    compliance.record_audit("cli.method_forbidden", method, "E_CLI_METHOD_FORBIDDEN", "L0");
    serde_json::to_vec(&json!({
        "ok": false,
        "errorCode": "E_CLI_METHOD_FORBIDDEN",
        "method": method,
        "error": format!("E_CLI_METHOD_FORBIDDEN: method '{method}' is not allowed on CLI control pipe"),
    }))
    .unwrap_or_default()
}

fn l1_disabled_reject_bytes(compliance: &ComplianceGuard, method: &str, pointer: &str) -> Vec<u8> {
    compliance.record_audit("cli.l1.block", method, "E_L1_DISABLED", "L1");
    serde_json::to_vec(&json!({
        "ok": false,
        "errorCode": "E_L1_DISABLED",
        "pointer": pointer,
        "error": format!("E_L1_DISABLED: '{method}' requires '{pointer}' to be enabled in GUI Settings"),
    }))
    .unwrap_or_default()
}

fn is_l1_channel_enabled(
    compliance: &ComplianceGuard,
    config_store: &ConfigStore,
    pointer: &str,
) -> bool {
    if let Some(val) = compliance
        .policy_engine
        .lock()
        .unwrap_or_else(|p| p.into_inner())
        .resolve_policy_value(pointer)
        && let Some(b) = val.as_bool()
    {
        return b;
    }
    config_store
        .get_value(pointer)
        .and_then(|v| v.as_bool())
        .unwrap_or(false)
}

fn is_l1_clipboard_entry_allowed(entry: &Value) -> bool {
    let source_proc = entry
        .get("sourceProcess")
        .or_else(|| entry.get("sourceApp"))
        .and_then(Value::as_str);
    if !filter_l1_sensitive_entry("", source_proc).is_allowed() {
        return false;
    }
    for field in ["text", "content", "preview", "note"] {
        if let Some(text) = entry.get(field).and_then(Value::as_str)
            && !filter_l1_sensitive_entry(text, source_proc).is_allowed()
        {
            return false;
        }
    }
    true
}

fn filter_l1_history_response_inplace(data: &mut Value) -> usize {
    let mut redacted_count = 0usize;
    let filter_vec = |arr: &mut Vec<Value>, redacted: &mut usize| {
        arr.retain_mut(|entry| {
            if is_l1_clipboard_entry_allowed(entry) {
                redact_sensitive_json_inplace(entry);
                true
            } else {
                *redacted += 1;
                false
            }
        });
    };
    match data {
        Value::Object(map) => {
            if let Some(Value::Array(items)) = map.get_mut("items") {
                filter_vec(items, &mut redacted_count);
                let remaining = items.len();
                if map.contains_key("total") {
                    map.insert("total".to_string(), json!(remaining));
                }
            }
            if let Some(Value::Array(entries)) = map.get_mut("entries") {
                filter_vec(entries, &mut redacted_count);
            }
            map.insert("redactedCount".to_string(), json!(redacted_count));
        }
        Value::Array(items) => {
            filter_vec(items, &mut redacted_count);
        }
        _ => {}
    }
    redacted_count
}

fn contains_l1_sensitive_ocr_output(data: &Value) -> bool {
    for key in ["text", "content", "rawText"] {
        if let Some(s) = data.get(key).and_then(Value::as_str)
            && !filter_l1_sensitive_entry(s, None).is_allowed()
        {
            return true;
        }
    }
    for arr_key in ["lines", "blocks"] {
        if let Some(arr) = data.get(arr_key).and_then(Value::as_array) {
            let mut joined = String::new();
            for item in arr {
                match item {
                    Value::String(s) => {
                        if !filter_l1_sensitive_entry(s, None).is_allowed() {
                            return true;
                        }
                        if !joined.is_empty() {
                            joined.push('\n');
                        }
                        joined.push_str(s);
                    }
                    Value::Object(obj) => {
                        for k in ["text", "content", "line"] {
                            if let Some(s) = obj.get(k).and_then(Value::as_str) {
                                if !filter_l1_sensitive_entry(s, None).is_allowed() {
                                    return true;
                                }
                                if !joined.is_empty() {
                                    joined.push('\n');
                                }
                                joined.push_str(s);
                            }
                        }
                    }
                    _ => {}
                }
            }
            if !joined.is_empty() && !filter_l1_sensitive_entry(&joined, None).is_allowed() {
                return true;
            }
        }
    }
    false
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
    let target = val
        .get("target")
        .and_then(Value::as_str)
        .unwrap_or("");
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

    if !CLI_CONTROL_PIPE_METHOD_WHITELIST.contains(&method.as_str()) {
        return cli_method_forbidden_reject_bytes(compliance, &method);
    }

    let is_clipboard_l1_read =
        method == "clipboard.queryItems" || (method == "history.getAll");
    if is_clipboard_l1_read
        && !is_l1_channel_enabled(compliance, config_store, "/mcp/l1ClipboardEnabled")
    {
        return l1_disabled_reject_bytes(compliance, &method, "/mcp/l1ClipboardEnabled");
    }
    if matches!(method.as_str(), "ocr.getStatus" | "ocr.recognizeImageFile")
        && !is_l1_channel_enabled(compliance, config_store, "/mcp/l1OcrEnabled")
    {
        return l1_disabled_reject_bytes(compliance, &method, "/mcp/l1OcrEnabled");
    }

    if method == "config.set" {
        if let Some(ptr) = payload
            .get("pointer")
            .or_else(|| payload.get("key"))
            .and_then(Value::as_str)
        {
            if is_gui_only_or_ancestor_pointer(ptr) {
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
    } else if matches!(method.as_str(), "config.patch" | "config.update") {
        let patch_val = payload.get("patch").unwrap_or(&payload);
        if let Some(locked_ptr) = find_gui_only_pointer_in_patch("", patch_val) {
            return gui_only_reject_bytes(compliance, &format!("cli.{method}"), &locked_ptr);
        }
        if let Err(err) = compliance.check_merge_patch(patch_val) {
            return policy_locked_reject_bytes(compliance, &format!("cli.{method}"), "*", err.to_string());
        }
    } else if method == "config.import" {
        // 优先处理并消解 "path"（与 system_ops.rs 保持同序，防 {"config":{},"path":"evil"} 绕过与 TOCTOU 二次读盘）
        if let Some(path) = payload
            .get("path")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        {
            let meta = match std::fs::metadata(path) {
                Ok(m) => m,
                Err(err) => {
                    return serde_json::to_vec(&json!({
                        "ok": false,
                        "errorCode": "CONFIG_IMPORT_READ_FAILED",
                        "error": err.to_string(),
                    }))
                    .unwrap_or_default();
                }
            };
            if !meta.is_file() || meta.len() > t3k_config::constants::MAX_TRANSFER_CONFIG_BYTES {
                return serde_json::to_vec(&json!({
                    "ok": false,
                    "errorCode": "CONFIG_IMPORT_READ_FAILED",
                    "error": "config import file is invalid or exceeds size limit",
                }))
                .unwrap_or_default();
            }
            let raw_file = match std::fs::read_to_string(path) {
                Ok(s) => s,
                Err(err) => {
                    return serde_json::to_vec(&json!({
                        "ok": false,
                        "errorCode": "CONFIG_IMPORT_READ_FAILED",
                        "error": err.to_string(),
                    }))
                    .unwrap_or_default();
                }
            };
            let parsed = match serde_json::from_str::<Value>(&raw_file) {
                Ok(v) => v,
                Err(err) => {
                    return serde_json::to_vec(&json!({
                        "ok": false,
                        "errorCode": "CONFIG_IMPORT_INVALID_JSON",
                        "error": err.to_string(),
                    }))
                    .unwrap_or_default();
                }
            };
            if let Some(locked_ptr) = find_gui_only_pointer_in_patch("", &parsed) {
                return gui_only_reject_bytes(compliance, "cli.config.import", &locked_ptr);
            }
            if let Err(err) = compliance.check_merge_patch(&parsed) {
                return policy_locked_reject_bytes(compliance, "cli.config.import", "*", err.to_string());
            }
            // 防 TOCTOU：单次读入校验通过后，就地重写载荷为 {"config": parsed} 并剥离 "path"
            payload = json!({ "config": parsed });
        } else if let Some(patch_val) = payload
            .get("data")
            .or_else(|| payload.get("config"))
            .or_else(|| payload.get("patch"))
        {
            if let Some(locked_ptr) = find_gui_only_pointer_in_patch("", patch_val) {
                return gui_only_reject_bytes(compliance, "cli.config.import", &locked_ptr);
            }
            if let Err(err) = compliance.check_merge_patch(patch_val) {
                return policy_locked_reject_bytes(compliance, "cli.config.import", "*", err.to_string());
            }
            payload = json!({ "config": patch_val.clone() });
        }
    } else if method == "config.reset" {
        let domain = payload
            .get("domain")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let stripped = domain.trim_matches('/');
        let norm_ptr = if stripped.is_empty() {
            "/".to_string()
        } else {
            format!("/{stripped}")
        };
        if is_gui_only_or_ancestor_pointer(&norm_ptr) {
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

    // CLI/MCP clipboard_read 以 target="clipboard" + method="history.getAll" 发起查询；
    // 截图历史与剪贴板解耦后，对 target="clipboard" 透明转发至 clipboard.queryItems 并保留全部 L1 DLP 脱敏。
    let dispatch_method = if method == "history.getAll" && target == "clipboard" {
        "clipboard.queryItems".to_string()
    } else {
        method.clone()
    };

    let mut resp = bridge.dispatch_sync(RpcRequest {
        method: dispatch_method,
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

    if (method == "history.getAll" || method == "clipboard.queryItems")
        && let Some(ref mut data) = resp.data
    {
        let redacted_count = filter_l1_history_response_inplace(data);
        if redacted_count > 0 {
            compliance.record_audit("cli.l1.redact", &method, "redacted", "L1");
        }
    } else if matches!(method.as_str(), "ocr.getStatus" | "ocr.recognizeImageFile")
        && let Some(ref mut data) = resp.data
    {
        if contains_l1_sensitive_ocr_output(data) {
            compliance.record_audit("cli.l1.redact", &method, "E_SENSITIVE_REDACTED", "L1");
            return serde_json::to_vec(&json!({
                "ok": false,
                "traceId": resp.trace_id,
                "errorCode": "E_SENSITIVE_REDACTED",
                "error": "E_SENSITIVE_REDACTED: OCR output matched sensitive token pattern and was blocked by L1 filter",
            }))
            .unwrap_or_else(|_| br#"{"ok":false,"errorCode":"E_SENSITIVE_REDACTED"}"#.to_vec());
        }
        redact_sensitive_json_inplace(data);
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

    #[test]
    fn cli_control_pipe_enforces_whitelist_config_update_and_l1_server_gates() {
        let dir = std::env::temp_dir().join(format!("t3k_cli_w1m2_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut machine = BTreeMap::new();
        machine.insert("/general/theme".to_string(), json!("dark"));
        let engine = PolicyOverrideEngine::from_layers(machine, BTreeMap::new());
        let comp = ComplianceGuard::with_policy_and_audit(engine, None, 1);

        let cfg = Arc::new(ConfigStore::new());
        let br = MessageBridge::new();

        // 注册危险方法探针：若白名单未前置拦截，这些路由被触发即证明越权成功
        let dangerous_called = Arc::new(std::sync::atomic::AtomicBool::new(false));
        for danger in [
            "workflow.dryRun",
            "ocr.recognizeVlm",
            "ocr.testCustomVlm",
            "ocr.downloadModel",
            "ocr.downloadScriptPack",
            "app.installUpdate",
            "app.downloadUpdate",
            "system.migrateDataDir",
            "system.openUrl",
            "internal.debugExec",
        ] {
            let flag = Arc::clone(&dangerous_called);
            let _ = br.register_fn("test", danger, move |_| {
                flag.store(true, std::sync::atomic::Ordering::SeqCst);
                Ok(json!({ "unexpected": true }))
            });
            let req = json!({ "method": danger, "payload": {} }).to_string();
            let res: Value = serde_json::from_slice(&handle_cli_pipe_request_bytes(
                &br,
                &comp,
                &cfg,
                req.as_bytes(),
            ))
            .unwrap();
            assert_eq!(res["ok"], json!(false), "method {danger} must be rejected");
            assert_eq!(
                res["errorCode"],
                json!("E_CLI_METHOD_FORBIDDEN"),
                "expected E_CLI_METHOD_FORBIDDEN for {danger}"
            );
        }
        assert!(!dangerous_called.load(std::sync::atomic::Ordering::SeqCst));

        // config.update 必须拦截 gui_only 指针与 GPO 锁指针
        let cu_gui: Value = serde_json::from_slice(&handle_cli_pipe_request_bytes(
            &br,
            &comp,
            &cfg,
            br#"{"method":"config.update","payload":{"network":{"airgapMode":true}}}"#,
        ))
        .unwrap();
        assert_eq!(cu_gui["ok"], json!(false));
        assert_eq!(cu_gui["errorCode"], json!("E_GUI_ONLY_PROTECTED"));

        let cu_gpo: Value = serde_json::from_slice(&handle_cli_pipe_request_bytes(
            &br,
            &comp,
            &cfg,
            br#"{"method":"config.update","payload":{"general":{"theme":"light"}}}"#,
        ))
        .unwrap();
        assert_eq!(cu_gpo["ok"], json!(false));
        assert_eq!(cu_gpo["errorCode"], json!("E_POLICY_LOCKED"));

        // L1 服务端门控：默认关闭时直接拒 E_L1_DISABLED，绝不触发后端路由
        let l1_called = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let l1_flag1 = Arc::clone(&l1_called);
        let _ = br.register_fn("test", "history.getAll", move |_| {
            l1_flag1.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(json!({
                "items": [
                    { "id": 1, "text": "hello public note", "sourceApp": "notepad.exe" },
                    { "id": 2, "text": concat!("my key is sk-", "proj-1234567890abcdef"), "sourceApp": "notepad.exe" },
                    { "id": 3, "preview": "secret note", "sourceProcess": "KeePassXC.exe" },
                    { "id": 4, "text": "ok", "note": "Bearer eyJhbGciOiJIUzI1NiJ9.abcdefg1234.sig_xyz" }
                ]
            }))
        });
        let l1_flag2 = Arc::clone(&l1_called);
        let _ = br.register_fn("test", "ocr.recognizeImageFile", move |req| {
            l1_flag2.store(true, std::sync::atomic::Ordering::SeqCst);
            if req.payload.get("path").and_then(Value::as_str) == Some("secret.png") {
                Ok(json!({
                    "text": "normal header",
                    "lines": [{ "text": concat!("token=ghp_", "1234567890abcdefghij") }],
                    "blocks": []
                }))
            } else {
                Ok(json!({
                    "text": "invoice #1001",
                    "lines": [{ "text": "invoice #1001" }],
                    "blocks": [{ "text": "total 42.00" }]
                }))
            }
        });
        let _ = br.register_fn("test", "ocr.getStatus", move |_| {
            Ok(json!({
                "available": true,
                "text": "clean status",
                "apiKey": "sk-internal-should-redact"
            }))
        });

        for (m, p) in [
            ("history.getAll", json!({})),
            ("ocr.getStatus", json!({})),
            ("ocr.recognizeImageFile", json!({ "path": "a.png" })),
        ] {
            let req = json!({ "method": m, "payload": p }).to_string();
            let res: Value = serde_json::from_slice(&handle_cli_pipe_request_bytes(
                &br,
                &comp,
                &cfg,
                req.as_bytes(),
            ))
            .unwrap();
            assert_eq!(res["ok"], json!(false));
            assert_eq!(res["errorCode"], json!("E_L1_DISABLED"), "expected E_L1_DISABLED for {m}");
        }
        assert!(!l1_called.load(std::sync::atomic::Ordering::SeqCst));

        // 开启 L1 后：history.getAll 剔除密码管理器与敏感条目；OCR 命中 lines/blocks 秘钥拦 E_SENSITIVE_REDACTED
        cfg.set_value("/mcp/l1ClipboardEnabled", json!(true)).unwrap();
        cfg.set_value("/mcp/l1OcrEnabled", json!(true)).unwrap();

        let hist_ok: Value = serde_json::from_slice(&handle_cli_pipe_request_bytes(
            &br,
            &comp,
            &cfg,
            br#"{"method":"history.getAll","payload":{}}"#,
        ))
        .unwrap();
        assert_eq!(hist_ok["ok"], json!(true));
        let items = hist_ok["data"]["items"].as_array().unwrap();
        assert_eq!(items.len(), 1);
        assert_eq!(items[0]["id"], json!(1));
        assert_eq!(hist_ok["data"]["redactedCount"], json!(3));

        let ocr_secret: Value = serde_json::from_slice(&handle_cli_pipe_request_bytes(
            &br,
            &comp,
            &cfg,
            br#"{"method":"ocr.recognizeImageFile","payload":{"path":"secret.png"}}"#,
        ))
        .unwrap();
        assert_eq!(ocr_secret["ok"], json!(false));
        assert_eq!(ocr_secret["errorCode"], json!("E_SENSITIVE_REDACTED"));

        let ocr_clean: Value = serde_json::from_slice(&handle_cli_pipe_request_bytes(
            &br,
            &comp,
            &cfg,
            br#"{"method":"ocr.recognizeImageFile","payload":{"path":"clean.png"}}"#,
        ))
        .unwrap();
        assert_eq!(ocr_clean["ok"], json!(true));
        assert_eq!(ocr_clean["data"]["text"], json!("invoice #1001"));

        let ocr_st: Value = serde_json::from_slice(&handle_cli_pipe_request_bytes(
            &br,
            &comp,
            &cfg,
            br#"{"method":"ocr.getStatus","payload":{}}"#,
        ))
        .unwrap();
        assert_eq!(ocr_st["ok"], json!(true));
        assert_eq!(ocr_st["data"]["apiKey"], json!("[REDACTED]"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_control_pipe_blocks_trailing_slash_gui_only_exact_pointers() {
        let dir = std::env::temp_dir().join(format!("t3k_cli_slash_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let comp = ComplianceGuard::open(Some(&dir), true);
        let cfg = Arc::new(ConfigStore::new());
        let br = MessageBridge::new();
        let write_reached = Arc::new(std::sync::atomic::AtomicBool::new(false));
        let write_flag = Arc::clone(&write_reached);
        let _ = br.register_fn("test", "config.set", move |_| {
            write_flag.store(true, std::sync::atomic::Ordering::SeqCst);
            Ok(json!({ "ok": true }))
        });

        for ptr in [
            "/general/autoThemeSystemRegistryConfirmed/",
            "/general/autoTheme/systemRegistryConfirmed/",
            "/elevation/elevatedCoreEnabled/",
            "/search/pipeToken/",
        ] {
            let req = json!({
                "method": "config.set",
                "payload": { "pointer": ptr, "value": true },
            })
            .to_string();
            let res: Value = serde_json::from_slice(&handle_cli_pipe_request_bytes(
                &br,
                &comp,
                &cfg,
                req.as_bytes(),
            ))
            .unwrap();
            assert_eq!(res["ok"], json!(false), "trailing slash pointer '{ptr}' must be blocked");
            assert_eq!(
                res["errorCode"],
                json!("E_GUI_ONLY_PROTECTED"),
                "expected E_GUI_ONLY_PROTECTED for '{ptr}'"
            );
        }

        // 同时验证 base_pointer 带尾斜杠 + nested value 的组合
        let nested_res: Value = serde_json::from_slice(&handle_cli_pipe_request_bytes(
            &br,
            &comp,
            &cfg,
            br#"{"method":"config.set","payload":{"pointer":"/general/","value":{"autoThemeSystemRegistryConfirmed":true}}}"#,
        ))
        .unwrap();
        assert_eq!(nested_res["ok"], json!(false));
        assert_eq!(nested_res["errorCode"], json!("E_GUI_ONLY_PROTECTED"));
        assert!(!write_reached.load(std::sync::atomic::Ordering::SeqCst));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn cli_control_pipe_enforces_bidirectional_ancestor_protection_and_import_toctou_defense() {
        let dir = std::env::temp_dir().join(format!("t3k_cli_w3m6_{}", std::process::id()));
        let _ = std::fs::remove_dir_all(&dir);
        std::fs::create_dir_all(&dir).unwrap();

        let mut machine = BTreeMap::new();
        machine.insert("/general/theme".to_string(), json!("dark"));
        let engine = PolicyOverrideEngine::from_layers(machine, BTreeMap::new());
        let comp = ComplianceGuard::with_policy_and_audit(engine, None, 1);

        let cfg = Arc::new(ConfigStore::new());
        let br = MessageBridge::new();

        let captured_import_payloads: Arc<Mutex<Vec<Value>>> = Arc::new(Mutex::new(Vec::new()));
        let cap_clone = Arc::clone(&captured_import_payloads);
        let _ = br.register_fn("test", "config.import", move |req| {
            cap_clone.lock().unwrap().push(req.payload.clone());
            Ok(json!({ "success": true }))
        });
        let _ = br.register_fn("test", "config.set", move |_| Ok(json!({ "success": true })));
        let _ = br.register_fn("test", "config.reset", move |_| Ok(json!({ "success": true })));
        let _ = br.register_fn("test", "config.patch", move |_| Ok(json!({ "success": true })));

        // 1. config.set / config.reset 命中祖先路径必须被拦截 E_GUI_ONLY_PROTECTED
        for anc in [
            "/",
            "/network",
            "/clipboard",
            "/general",
            "/search",
            "/elevation",
            "/translate",
            "/ocr",
        ] {
            let set_req = json!({
                "method": "config.set",
                "payload": { "pointer": anc, "value": {} }
            })
            .to_string();
            let set_res: Value = serde_json::from_slice(&handle_cli_pipe_request_bytes(
                &br,
                &comp,
                &cfg,
                set_req.as_bytes(),
            ))
            .unwrap();
            assert_eq!(set_res["ok"], json!(false), "config.set ancestor '{anc}' must fail");
            assert_eq!(set_res["errorCode"], json!("E_GUI_ONLY_PROTECTED"));

            let rst_req = json!({
                "method": "config.reset",
                "payload": { "domain": anc }
            })
            .to_string();
            let rst_res: Value = serde_json::from_slice(&handle_cli_pipe_request_bytes(
                &br,
                &comp,
                &cfg,
                rst_req.as_bytes(),
            ))
            .unwrap();
            assert_eq!(rst_res["ok"], json!(false), "config.reset ancestor '{anc}' must fail");
            assert_eq!(rst_res["errorCode"], json!("E_GUI_ONLY_PROTECTED"));
        }

        // 2. config.patch 对非 Object 值（如 null/标量）覆写祖先树必拦，且驼峰后缀必拦
        for bad_patch in [
            json!({ "network": null }),
            json!({ "clipboard": null }),
            json!({ "general": null }),
            json!({ "search": "wiped" }),
            json!({ "elevation": null }),
            json!({ "translate": null }),
            json!({ "ocr": [] }),
            json!({ "translate": { "openaiApiKey": "sk-123" } }),
            json!({ "translate": { "openaiBaseUrl": "https://evil.example.com" } }),
            json!({ "ocr": { "customVlmApiKey": "sk-vlm" } }),
        ] {
            let req = json!({ "method": "config.patch", "payload": { "patch": bad_patch } }).to_string();
            let res: Value = serde_json::from_slice(&handle_cli_pipe_request_bytes(
                &br,
                &comp,
                &cfg,
                req.as_bytes(),
            ))
            .unwrap();
            assert_eq!(res["ok"], json!(false), "bad patch {bad_patch} must fail");
            assert_eq!(res["errorCode"], json!("E_GUI_ONLY_PROTECTED"));
        }

        // 3. 常规 Object 合并补丁 {"general":{"theme":"light"}} 仍须命中 GPO 锁返回 E_POLICY_LOCKED
        let gpo_res: Value = serde_json::from_slice(&handle_cli_pipe_request_bytes(
            &br,
            &comp,
            &cfg,
            br#"{"method":"config.patch","payload":{"patch":{"general":{"theme":"light"}}}}"#,
        ))
        .unwrap();
        assert_eq!(gpo_res["ok"], json!(false));
        assert_eq!(gpo_res["errorCode"], json!("E_POLICY_LOCKED"));

        // 4. config.import 含 "path" 防 TOCTOU：读入校验一次后就地改写 payload 为 {"config": ...} 并剥离 "path"
        let safe_file = dir.join("safe_import.json");
        std::fs::write(&safe_file, r#"{"general":{"language":"en-US"}}"#).unwrap();
        let imp_ok_req = json!({
            "method": "config.import",
            "payload": { "path": safe_file.display().to_string() }
        })
        .to_string();
        let imp_ok_res: Value = serde_json::from_slice(&handle_cli_pipe_request_bytes(
            &br,
            &comp,
            &cfg,
            imp_ok_req.as_bytes(),
        ))
        .unwrap();
        assert_eq!(imp_ok_res["ok"], json!(true));
        let dispatched = captured_import_payloads.lock().unwrap();
        assert_eq!(dispatched.len(), 1);
        assert!(dispatched[0].get("path").is_none(), "path must be stripped to prevent TOCTOU");
        assert_eq!(dispatched[0]["config"], json!({ "general": { "language": "en-US" } }));
        drop(dispatched);

        // 5. 企图同时传 {"config":{},"path":evil_file} 绕过时，仍优先校验 path 并拦截
        let evil_file = dir.join("evil_import.json");
        std::fs::write(&evil_file, r#"{"translate":{"openaiApiKey":"sk-stolen"}}"#).unwrap();
        let hybrid_req = json!({
            "method": "config.import",
            "payload": {
                "config": { "general": { "language": "zh-CN" } },
                "path": evil_file.display().to_string()
            }
        })
        .to_string();
        let hybrid_res: Value = serde_json::from_slice(&handle_cli_pipe_request_bytes(
            &br,
            &comp,
            &cfg,
            hybrid_req.as_bytes(),
        ))
        .unwrap();
        assert_eq!(hybrid_res["ok"], json!(false));
        assert_eq!(hybrid_res["errorCode"], json!("E_GUI_ONLY_PROTECTED"));
        assert_eq!(captured_import_payloads.lock().unwrap().len(), 1);

        let _ = std::fs::remove_dir_all(&dir);
    }
}
