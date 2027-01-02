//! `t3k-diagnostics` — 10 维本地隐私脱敏引擎、SHA-256 PoW、纯 Rust ZIP 诊断包与反馈追踪仓。

pub mod bundle;
pub mod constants;
pub mod module;
pub mod pow;
pub mod redactor;

pub use bundle::{
    FeedbackBundlePreview, FeedbackHistorySnapshot, FeedbackHistoryStore, FeedbackSubmissionInput,
    RemoteFeedbackStatusUpdate, TrackedFeedbackItem, ZipCompressionMethod, ZipEntry,
    build_diagnostic_preview, build_gateway_status_url, build_zip_bytes,
    export_diagnostic_zip_bundle, extract_all_zip_entries, extract_issue_number,
    is_gateway_snapshot_stale_for_forced_refresh, is_safe_zip_entry_name, normalize_feedback_type,
    parse_utc_iso8601_epoch_seconds, write_zip_file,
};
pub use constants::{
    DEFAULT_FEEDBACK_RELAY_ENDPOINT, DEFAULT_FEEDBACK_STATUS_ENDPOINT,
    DEFAULT_POW_LEADING_ZERO_HEX, DIAGNOSTICS_MODULE_ID, GITHUB_ISSUES_NEW_URL,
};
pub use module::{DiagnosticsFeatureModule, DiagnosticsService};
pub use pow::{
    PowSolution, compute_lightweight_pow_nonce, compute_pow_digest_hex, solve_pow_challenge,
    verify_pow_nonce,
};
pub use redactor::{RedactionReport, redact_sensitive_text};

#[cfg(test)]
mod tests {
    use std::collections::HashMap;
    use std::sync::Arc;

    use serde_json::json;
    use t3k_config::ConfigStore;
    use t3k_extension_sdk::{ModuleRegistry, ModuleState, RpcRequest};

    use super::*;

    #[test]
    fn redactor_10_dimensions_and_strictly_exempts_four_part_version_numbers() {
        let sample = concat!(
            "Path: C:\\Users\\张三\\AppData\\Local\\Tools3000\\config.json\n",
            "Url: https://admin:s3cr3tPass@nas.local/dav\n",
            "Auth: Bearer eyJhbGciOiJIUzI1NiIsInR5cCI6IkpXVCJ9.eyJzdWIiOiIxMjM0NTY3ODkwIn0.signature123456\n",
            "Key: sk-",
            "proj-abcdefghijklmnopqrstuvwx123456\n",
            "Cookie: session_id=abc123456; token=xyz987\n",
            "Secret: password=MySuperPassword99\n",
            "Mail: dev.user@example.com\n",
            "SID: S-1-5-21-3623811015-3361044348-30300820-1013\n",
            "PrivateIP: 192.168.1.42 and 10.0.0.8 and Loopback 127.0.0.1 and 0.0.0.0\n",
            "Versions: 1.7.25.0, v1.7.25.0, Tools3000_Service.exe (1.7.25.0), version=10.0.26100.1\n",
            "Phone: 13812345678\n",
            "IdCard: 11010519900307123X\n",
        );

        let report = redact_sensitive_text(sample);
        assert!(report.total_replacements >= 11);

        // 全部 10 维敏感信息必须脱敏
        assert!(report.redacted_text.contains(r"C:\Users\<USER>\AppData"));
        assert!(!report.redacted_text.contains("张三"));
        assert!(report.redacted_text.contains("https://[REDACTED_CRED]@nas.local/dav"));
        assert!(!report.redacted_text.contains("s3cr3tPass"));
        assert!(report.redacted_text.contains("[REDACTED_TOKEN]"));
        assert!(report.redacted_text.contains("[REDACTED_KEY]"));
        assert!(!report.redacted_text.contains("sk-proj-"));
        assert!(report.redacted_text.contains("[REDACTED_COOKIE]"));
        assert!(!report.redacted_text.contains("session_id=abc123456"));
        assert!(report.redacted_text.contains("[REDACTED_SECRET]"));
        assert!(!report.redacted_text.contains("MySuperPassword99"));
        assert!(report.redacted_text.contains("[REDACTED_EMAIL]"));
        assert!(!report.redacted_text.contains("dev.user@example.com"));
        assert!(report.redacted_text.contains("S-1-5-21-[REDACTED_SID]"));
        assert!(report.redacted_text.contains("[REDACTED_IP]"));
        assert!(!report.redacted_text.contains("192.168.1.42"));
        assert!(!report.redacted_text.contains("10.0.0.8"));
        assert!(report.redacted_text.contains("[REDACTED_PHONE]"));
        assert!(!report.redacted_text.contains("13812345678"));
        assert!(report.redacted_text.contains("[REDACTED_ID]"));
        assert!(!report.redacted_text.contains("11010519900307123X"));

        // 严守回环与四段版本号 1.7.25.0 绝不被误判脱敏为 IPv4
        assert!(report.redacted_text.contains("127.0.0.1"));
        assert!(report.redacted_text.contains("0.0.0.0"));
        assert!(report.redacted_text.contains("Versions: 1.7.25.0, v1.7.25.0, Tools3000_Service.exe (1.7.25.0), version=10.0.26100.1"));
    }

    #[test]
    fn pow_solver_and_verifier_work_deterministically() {
        let sol = solve_pow_challenge("t3k-feedback-2026", 3).expect("solve pow");
        assert!(sol.digest_hex.starts_with("000"));
        assert!(verify_pow_nonce("t3k-feedback-2026", &sol.nonce, 3));
        assert!(!verify_pow_nonce("t3k-feedback-tampered", &sol.nonce, 3));
    }

    #[test]
    fn pure_rust_zip_bundle_and_feedback_history_store_roundtrip() {
        let temp_dir = std::env::temp_dir().join(format!(
            "t3k_diag_zip_test_{}",
            std::process::id()
        ));
        let zip_path = temp_dir.join("diag_bundle.zip");

        let input = FeedbackSubmissionInput {
            feedback_type: "bug".to_string(),
            title: "1.7.25.0 启动诊断".to_string(),
            description: "用户 C:\\Users\\Alice\\Desktop 联系 test@example.com 版本 1.7.25.0".to_string(),
            include_logs: true,
            main_log_excerpt: "line1 192.168.10.5\nline2 version=1.7.25.0\n".to_string(),
            ..Default::default()
        };
        let (preview, written) = export_diagnostic_zip_bundle(&input, &zip_path).unwrap();
        assert!(written > 100);
        assert!(preview.total_redactions >= 3);

        // 纯 Rust 解包并校验 CRC32 与脱敏内容
        let raw_zip = std::fs::read(&zip_path).unwrap();
        let entries = extract_all_zip_entries(&raw_zip).unwrap();
        assert!(entries.iter().any(|(n, _)| n == "report.md"));
        assert!(entries.iter().any(|(n, _)| n == "environment.json"));
        let log_entry = entries
            .iter()
            .find(|(n, _)| n == "tools3000_redacted.log")
            .unwrap();
        let log_text = String::from_utf8(log_entry.1.clone()).unwrap();
        assert!(!log_text.contains("192.168.10.5"));
        assert!(log_text.contains("version=1.7.25.0"));

        // FeedbackHistoryStore 追踪、未读、已读与冷却节流
        let history_file = temp_dir.join("feedback_history.json");
        let store = FeedbackHistoryStore::with_file(history_file.clone());
        assert!(
            store
                .record_submitted(0, "#420", "", "Sig timeout", "bug", "2026-12-26T10:00:00Z")
                .unwrap()
        );
        let mut updates = HashMap::new();
        updates.insert(
            420,
            RemoteFeedbackStatusUpdate {
                issue_number: 420,
                state: "closed".to_string(),
                state_reason: "completed".to_string(),
                latest_reply_author: "yuan278501381".to_string(),
                latest_reply_is_maintainer: true,
                latest_reply_body: "已在 1.7.25.0 修复".to_string(),
                latest_reply_at: "2026-12-26T12:00:00Z".to_string(),
                ..Default::default()
            },
        );
        let refreshed = store
            .apply_remote_updates(&updates, "gateway", "2026-12-26T12:05:00Z", 1_766_750_700, true)
            .unwrap();
        assert_eq!(refreshed.unread_count, 1);

        let read = store.mark_read(420).unwrap();
        assert_eq!(read.unread_count, 0);

        let _ = std::fs::remove_dir_all(&temp_dir);
    }

    #[test]
    fn feature_module_registers_feedback_rpcs_lazily() {
        let cfg = Arc::new(ConfigStore::new());
        let hist = Arc::new(FeedbackHistoryStore::in_memory());
        let svc = Arc::new(DiagnosticsService::new(cfg, hist));
        let mut reg = ModuleRegistry::new();
        reg.register(Box::new(DiagnosticsFeatureModule::new(svc))).unwrap();

        assert_eq!(
            reg.state_of(DIAGNOSTICS_MODULE_ID),
            Some(ModuleState::Registered)
        );
        let resp = reg.dispatch_rpc(&RpcRequest {
            method: "feedback.redactText".to_string(),
            trace_id: "trace-diag-1".to_string(),
            payload: json!({ "text": "v1.7.25.0 ip=10.1.2.3" }),
        });
        assert!(resp.ok);
        assert_eq!(reg.state_of(DIAGNOSTICS_MODULE_ID), Some(ModuleState::Active));
        let redacted = resp.data.unwrap()["redactedText"].as_str().unwrap().to_string();
        assert!(redacted.contains("v1.7.25.0"));
        assert!(!redacted.contains("10.1.2.3"));
    }
}
