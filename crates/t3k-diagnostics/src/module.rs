//! `DiagnosticsService` 门面与 `t3k-extension-sdk::FeatureModule` 实现（注册 `feedback.*` RPC）。

use std::path::PathBuf;
use std::sync::Arc;

use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_extension_sdk::{
    ActivationPolicy, CompatDimension, ConfigSectionSpec, FaultDomain, FeatureModule,
    ModuleDescriptor, RpcError, RpcRegistrationError, RpcRouter,
};
use t3k_logging::t3k_info;

use crate::bundle::{
    FeedbackHistoryStore, FeedbackSubmissionInput, build_diagnostic_preview,
    export_diagnostic_zip_bundle,
};
use crate::constants::{DEFAULT_POW_LEADING_ZERO_HEX, DIAGNOSTICS_MODULE_ID};
use crate::pow::solve_pow_challenge;
use crate::redactor::redact_sensitive_text;

/// 诊断与反馈领域服务门面。
pub struct DiagnosticsService {
    config: Arc<ConfigStore>,
    history: Arc<FeedbackHistoryStore>,
}

impl DiagnosticsService {
    pub fn new(config: Arc<ConfigStore>, history: Arc<FeedbackHistoryStore>) -> Self {
        Self { config, history }
    }

    pub fn history(&self) -> &Arc<FeedbackHistoryStore> {
        &self.history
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
            let input: FeedbackSubmissionInput = serde_json::from_value(req.payload.clone())
                .unwrap_or_else(|_| FeedbackSubmissionInput {
                    include_logs: true,
                    ..Default::default()
                });
            let relay = svc.configured_relay_endpoint();
            let preview = build_diagnostic_preview(&input, Some(&relay));
            serde_json::to_value(preview)
                .map_err(|e| RpcError::new("SERIALIZE_ERROR", e.to_string()))
        })?;

        let svc = Arc::clone(&self.service);
        router.register_fn(owner, "feedback.submit", move |req| {
            let input: FeedbackSubmissionInput = serde_json::from_value(req.payload.clone())
                .unwrap_or_else(|_| FeedbackSubmissionInput {
                    include_logs: true,
                    ..Default::default()
                });
            let output_zip = req
                .payload
                .get("outputZipPath")
                .and_then(Value::as_str)
                .map(PathBuf::from);
            let relay = svc.configured_relay_endpoint();
            if let Some(zip_path) = output_zip {
                let (preview, bytes_written) = export_diagnostic_zip_bundle(&input, &zip_path)
                    .map_err(|e| RpcError::new("EXPORT_ZIP_FAILED", e))?;
                Ok(json!({
                    "ok": true,
                    "mode": "github_direct",
                    "issueUrl": preview.github_issue_url,
                    "exportedBundlePath": zip_path.to_string_lossy(),
                    "bytesWritten": bytes_written,
                    "totalRedactions": preview.total_redactions,
                    "markdownReport": preview.markdown_report,
                }))
            } else {
                let preview = build_diagnostic_preview(&input, Some(&relay));
                Ok(json!({
                    "ok": true,
                    "mode": "github_direct",
                    "issueUrl": preview.github_issue_url,
                    "totalRedactions": preview.total_redactions,
                    "markdownReport": preview.markdown_report,
                }))
            }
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
