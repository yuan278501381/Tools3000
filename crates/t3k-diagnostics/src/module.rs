//! `DiagnosticsService` 门面与 `t3k-extension-sdk::FeatureModule` 实现（注册 `feedback.*` RPC）。

use std::path::PathBuf;
use std::sync::{Arc, Mutex};

use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_extension_sdk::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, FaultDomain, FeatureModule,
    ModuleDescriptor, RpcError, RpcRegistrationError, RpcRouter,
};
use t3k_logging::t3k_info;
use t3k_system::format_utc_now_iso8601;

use crate::bundle::{
    FeedbackHistoryStore, FeedbackSubmissionInput, build_diagnostic_preview,
    collect_decoded_attachments, current_epoch_secs, export_diagnostic_zip_bundle,
    extract_issue_number, normalize_feedback_type,
};
use crate::constants::{DEFAULT_POW_LEADING_ZERO_HEX, DIAGNOSTICS_MODULE_ID};
use crate::pow::solve_pow_challenge;
use crate::redactor::redact_sensitive_text;

/// Relay 网关提交请求载荷（供宿主层注入真实 WinHTTP 传输器，遵循依赖倒置）。
#[derive(Debug, Clone)]
pub struct FeedbackRelayRequest {
    pub endpoint: String,
    pub pow_challenge: String,
    pub pow_nonce: String,
    pub payload_json: String,
}

/// Relay 网关提交结果。
#[derive(Debug, Clone, Default)]
pub struct FeedbackRelayResponse {
    pub ok: bool,
    pub status_code: u16,
    pub issue_number: i32,
    pub tracking_id: String,
    pub issue_url: String,
    pub error_message: String,
}

/// 可插拔 Relay 提交器回调（DIP，默认离线回退 GitHub 直提并落盘脱敏 ZIP）。
pub type FeedbackRelaySubmitter =
    Arc<dyn Fn(&FeedbackRelayRequest) -> Result<FeedbackRelayResponse, String> + Send + Sync>;

/// 诊断与反馈领域服务门面。
pub struct DiagnosticsService {
    config: Arc<ConfigStore>,
    history: Arc<FeedbackHistoryStore>,
    data_dir: Mutex<Option<PathBuf>>,
    relay_submitter: Mutex<Option<FeedbackRelaySubmitter>>,
}

impl DiagnosticsService {
    pub fn new(config: Arc<ConfigStore>, history: Arc<FeedbackHistoryStore>) -> Self {
        Self {
            config,
            history,
            data_dir: Mutex::new(None),
            relay_submitter: Mutex::new(None),
        }
    }

    /// 绑定主数据目录，供 `feedback.preview` / `feedback.submit` 自动读取 `logs/` 与 `crashes/` 并生成默认诊断包。
    pub fn set_data_dir(&self, dir: PathBuf) {
        let mut g = match self.data_dir.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *g = Some(dir);
    }

    /// 注入 Relay 网络直提器（供 `t3k-app` 挂载真实 WinHTTP POST 实现）。
    pub fn set_relay_submitter(&self, submitter: FeedbackRelaySubmitter) {
        let mut g = match self.relay_submitter.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        };
        *g = Some(submitter);
    }

    pub fn history(&self) -> &Arc<FeedbackHistoryStore> {
        &self.history
    }

    fn configured_data_dir(&self) -> Option<PathBuf> {
        match self.data_dir.lock() {
            Ok(g) => g.clone(),
            Err(p) => p.into_inner().clone(),
        }
    }

    fn configured_relay_endpoint(&self) -> String {
        self.config
            .get_or("/feedback/relayEndpoint", String::new())
    }
}

/// OCP `FeatureModule` 实现（默认惰性激活 `LazyOnCommand`）。
pub struct DiagnosticsFeatureModule {
    service: Arc<DiagnosticsService>,
}

impl DiagnosticsFeatureModule {
    pub fn new(service: Arc<DiagnosticsService>) -> Self {
        Self { service }
    }

    pub fn service(&self) -> &Arc<DiagnosticsService> {
        &self.service
    }
}

impl FeatureModule for DiagnosticsFeatureModule {
    fn descriptor(&self) -> ModuleDescriptor {
        ModuleDescriptor {
            id: DIAGNOSTICS_MODULE_ID.to_string(),
            i18n_namespace: "feedback".to_string(),
            fault_domain: FaultDomain::CoreHost,
            activation_policy: ActivationPolicy::LazyOnCommand,
            hotkeys: Vec::new(),
            config_sections: vec![ConfigSectionSpec {
                section_pointer: "/feedback".to_string(),
                schema_version: 1,
                defaults: json!({
                    "relayEndpoint": "",
                }),
            }],
            compat_dimensions: vec![
                CompatDimension::EnterpriseProxyAndWinHttpCerts,
                CompatDimension::PortableAndAtomicPersistence,
            ],
        }
    }

    fn register_rpc(&self, router: &mut RpcRouter) -> Result<(), RpcRegistrationError> {
        let owner = DIAGNOSTICS_MODULE_ID;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "feedback.preview", move |req| {
            let mut input: FeedbackSubmissionInput = serde_json::from_value(req.payload.clone())
                .unwrap_or_else(|_| FeedbackSubmissionInput {
                    include_logs: true,
                    ..Default::default()
                });
            if input.data_dir.is_none() {
                input.data_dir = svc.configured_data_dir();
            }
            let relay = svc.configured_relay_endpoint();
            let preview = build_diagnostic_preview(&input, Some(&relay));
            serde_json::to_value(preview)
                .map_err(|e| RpcError::new("SERIALIZE_ERROR", e.to_string()))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "feedback.submit", move |req| {
            let mut input: FeedbackSubmissionInput = serde_json::from_value(req.payload.clone())
                .unwrap_or_else(|_| FeedbackSubmissionInput {
                    include_logs: true,
                    ..Default::default()
                });
            if input.data_dir.is_none() {
                input.data_dir = svc.configured_data_dir();
            }
            let ftype = normalize_feedback_type(&input.feedback_type);
            let channel = input.submit_channel.trim().to_ascii_lowercase();
            let relay = svc.configured_relay_endpoint();
            let preview = build_diagnostic_preview(&input, Some(&relay));
            let decoded_attachments = collect_decoded_attachments(&input);
            let now_unix = current_epoch_secs();
            let now_iso = format_utc_now_iso8601();

            let mut relay_fallback_reason = String::new();
            if channel == "relay" {
                if !preview.relay_configured {
                    relay_fallback_reason = "relay_not_configured".to_string();
                } else {
                    let submitter_opt = match svc.relay_submitter.lock() {
                        Ok(g) => g.clone(),
                        Err(p) => p.into_inner().clone(),
                    };
                    if let Some(submitter) = submitter_opt {
                        let challenge = format!("t3k-{now_unix}");
                        let nonce = solve_pow_challenge(&challenge, DEFAULT_POW_LEADING_ZERO_HEX)
                            .map(|s| s.nonce)
                            .unwrap_or_else(|| "0".to_string());
                        let relay_shots: Vec<Value> = decoded_attachments
                            .iter()
                            .map(|att| {
                                json!({
                                    "name": att.zip_entry_name,
                                    "originalName": redact_sensitive_text(&att.display_name).redacted_text,
                                    "kind": att.kind,
                                    "size": att.raw_bytes.len(),
                                    "dataUri": att.data_uri,
                                    "durationSec": att.duration_sec,
                                })
                            })
                            .collect();
                        let relay_payload = json!({
                            "type": ftype,
                            "title": input.title,
                            "description": redact_sensitive_text(&input.description).redacted_text,
                            "stepsToReproduce": redact_sensitive_text(&input.steps_to_reproduce).redacted_text,
                            "contact": input.contact,
                            "environment": preview.environment,
                            "redactedMainLog": if input.include_logs { preview.redacted_main_log.as_str() } else { "" },
                            "redactedServiceLog": if input.include_logs { preview.redacted_service_log.as_str() } else { "" },
                            "redactedWindowKitLog": if input.include_logs { preview.redacted_window_kit_log.as_str() } else { "" },
                            "redactedLatestCrash": if input.include_logs { preview.redacted_latest_crash.as_str() } else { "" },
                            "redactedLastUncleanTail": if input.include_logs { preview.redacted_last_unclean_tail.as_str() } else { "" },
                            "screenshots": relay_shots,
                        });
                        let relay_req = FeedbackRelayRequest {
                            endpoint: preview.relay_endpoint.clone(),
                            pow_challenge: challenge,
                            pow_nonce: nonce,
                            payload_json: relay_payload.to_string(),
                        };
                        match submitter(&relay_req) {
                            Ok(resp) if resp.ok => {
                                let issue_num = extract_issue_number(
                                    resp.issue_number,
                                    &resp.tracking_id,
                                    &resp.issue_url,
                                );
                                let final_issue_url = if resp.issue_url.trim().is_empty() {
                                    preview.github_issue_url.clone()
                                } else {
                                    resp.issue_url.clone()
                                };
                                if issue_num > 0 {
                                    let _ = svc.history.record_submitted(
                                        issue_num,
                                        &resp.tracking_id,
                                        &final_issue_url,
                                        &input.title,
                                        ftype,
                                        &now_iso,
                                    );
                                }
                                if ftype == "bug" {
                                    let _ = svc.config.set_value(
                                        "/feedback/lastBugSubmitUnix",
                                        Value::from(now_unix),
                                    );
                                }
                                return Ok(json!({
                                    "ok": true,
                                    "mode": "relay_submitted",
                                    "issueNumber": issue_num,
                                    "trackingId": resp.tracking_id,
                                    "issueUrl": final_issue_url,
                                    "bundleRequired": false,
                                    "attachmentCount": decoded_attachments.len(),
                                    "totalRedactions": preview.total_redactions,
                                    "markdownReport": preview.markdown_report,
                                }));
                            }
                            Ok(resp) => {
                                relay_fallback_reason = if resp.error_message.is_empty() {
                                    format!("relay_http_{}", resp.status_code)
                                } else {
                                    resp.error_message
                                };
                            }
                            Err(err) => {
                                relay_fallback_reason = err;
                            }
                        }
                    } else {
                        relay_fallback_reason = "relay_transport_not_attached".to_string();
                    }
                }
            }

            // 轨 2（GitHub 直提或 Relay 失败自动降级）：需要诊断包/附件时默认自动生成脱敏 .zip
            let explicit_zip = req
                .payload
                .get("outputZipPath")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(PathBuf::from);
            let target_zip = explicit_zip.or_else(|| {
                if !preview.bundle_required {
                    return None;
                }
                let base_dir = input
                    .data_dir
                    .clone()
                    .unwrap_or_else(std::env::temp_dir)
                    .join("feedback_bundles");
                Some(base_dir.join(format!("tools3000-feedback-{now_unix}.zip")))
            });

            let mut exported_path_str = String::new();
            let mut bytes_written = 0usize;
            if let Some(zip_path) = target_zip {
                let (_, written) = export_diagnostic_zip_bundle(&input, &zip_path)
                    .map_err(|e| RpcError::new("EXPORT_ZIP_FAILED", e))?;
                exported_path_str = zip_path.to_string_lossy().into_owned();
                bytes_written = written;
            }

            // 若载荷附带已追踪单号（或测试注入），同步落盘 FeedbackHistoryStore
            let explicit_issue_num = req
                .payload
                .get("issueNumber")
                .and_then(Value::as_i64)
                .unwrap_or(0) as i32;
            let tracking_id = req
                .payload
                .get("trackingId")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let recorded_issue_num =
                extract_issue_number(explicit_issue_num, tracking_id, &preview.github_issue_url);
            if recorded_issue_num > 0 {
                let _ = svc.history.record_submitted(
                    recorded_issue_num,
                    tracking_id,
                    &preview.github_issue_url,
                    &input.title,
                    ftype,
                    &now_iso,
                );
            }
            if ftype == "bug" {
                let _ = svc
                    .config
                    .set_value("/feedback/lastBugSubmitUnix", Value::from(now_unix));
            }

            Ok(json!({
                "ok": true,
                "mode": "github_direct",
                "issueUrl": preview.github_issue_url,
                "issueNumber": recorded_issue_num,
                "exportedBundlePath": exported_path_str,
                "bundlePath": exported_path_str,
                "bytesWritten": bytes_written,
                "bundleRequired": preview.bundle_required,
                "attachmentCount": decoded_attachments.len(),
                "totalRedactions": preview.total_redactions,
                "markdownReport": preview.markdown_report,
                "relayFallbackReason": relay_fallback_reason,
            }))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "feedback.getHistory", move |_req| {
            let snap = svc.history.get_history();
            serde_json::to_value(snap).map_err(|e| RpcError::new("SERIALIZE_ERROR", e.to_string()))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "feedback.markHistoryRead", move |req| {
            let issue_num = req
                .payload
                .get("issueNumber")
                .and_then(Value::as_i64)
                .unwrap_or(0) as i32;
            let snap = svc
                .history
                .mark_read(issue_num)
                .map_err(|e| RpcError::new("HISTORY_ERROR", e))?;
            serde_json::to_value(snap).map_err(|e| RpcError::new("SERIALIZE_ERROR", e.to_string()))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "feedback.clearHistory", move |req| {
            let issue_num = req
                .payload
                .get("issueNumber")
                .and_then(Value::as_i64)
                .unwrap_or(0) as i32;
            let snap = svc
                .history
                .clear_history(issue_num)
                .map_err(|e| RpcError::new("HISTORY_ERROR", e))?;
            serde_json::to_value(snap).map_err(|e| RpcError::new("SERIALIZE_ERROR", e.to_string()))
        })?;

        router.register_fn(owner, "feedback.redactText", |req| {
            let raw = req
                .payload
                .get("text")
                .and_then(Value::as_str)
                .unwrap_or_default();
            let report = redact_sensitive_text(raw);
            serde_json::to_value(report)
                .map_err(|e| RpcError::new("SERIALIZE_ERROR", e.to_string()))
        })?;

        router.register_fn(owner, "feedback.solvePow", |req| {
            let challenge = req
                .payload
                .get("challenge")
                .and_then(Value::as_str)
                .ok_or_else(|| RpcError::new("INVALID_PARAMS", "missing challenge"))?;
            let zeros = req
                .payload
                .get("leadingZeroHexDigits")
                .and_then(Value::as_u64)
                .unwrap_or(u64::from(DEFAULT_POW_LEADING_ZERO_HEX)) as u32;
            let sol = solve_pow_challenge(challenge, zeros)
                .ok_or_else(|| RpcError::new("POW_EXHAUSTED", "failed to find pow nonce"))?;
            serde_json::to_value(sol).map_err(|e| RpcError::new("SERIALIZE_ERROR", e.to_string()))
        })?;

        Ok(())
    }

    fn on_activate(&self) -> Result<(), String> {
        t3k_info!("[INFO] t3k-diagnostics 模块已按需惰性激活");
        Ok(())
    }
}
