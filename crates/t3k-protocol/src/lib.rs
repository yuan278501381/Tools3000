//! `t3k-protocol` — Layer 2 纯跨平台纯 `std` 零外部依赖控制契约。
//!
//! 核心保证：
//! - 默认特性下 **0 crates.io 第三方依赖**（可选 `serde` feature 默认关闭），保障 `src/cli` `< 3ms` 冷启动与 ~250KB 单文件体积；
//! - 统一命令/查询信封、`ControlTransport` Trait、4 级安全门控 (`L0..L3`)、`gui_only` 强制保护与标准错误码；
//! - ~15 个高内聚 MCP 领域工具清单（100% 保留 `search_files` / `search_content` / `get_index_status`）+ `describe_schema`；
//! - L1 秘钥/Token 无外部正则硬过滤 + 密码管理器黑名单 + L3 非阻塞 `PendingActionDraft` 审批队列。

pub mod approval;
pub mod constants;
pub mod envelope;
pub mod error;
pub mod security;
pub mod tools;
pub mod transport;

pub use approval::{ApprovalDraftQueue, ApprovalDraftStatus, PendingActionDraft, ProposedAction};
pub use constants::{
    CLI_PIPE_CHANNEL_TAG, DEFAULT_L3_DRAFT_TTL_MS, L1_MAX_INSPECT_BYTES, L3_APPROVAL_CALMDOWN_MS,
    MAX_CLI_REQUEST_BYTES, MAX_CONTROL_FRAME_BYTES, MAX_PENDING_L3_DRAFTS, MCP_PROTOCOL_VERSION,
    MCP_SERVER_NAME, PROTOCOL_VERSION, UDS_SOCKET_EXTENSION,
};
pub use envelope::{ControlEnvelopeKind, ControlRequest, ControlResponse, push_json_str};
pub use error::{
    E_AIRGAP_BLOCKED, E_APPROVAL_CALMDOWN_ACTIVE, E_APPROVAL_EXPIRED, E_APPROVAL_QUEUE_FULL,
    E_DRY_RUN_UNSUPPORTED, E_EXTERNAL_API_DISABLED, E_GUI_ONLY_PROTECTED, E_HOST_OFFLINE,
    E_INVALID_PARAMS, E_L1_DISABLED, E_POLICY_LOCKED, E_SENSITIVE_REDACTED, E_TRANSPORT_IO,
    E_UNKNOWN_TOOL, ProtocolError, ProtocolErrorCode,
};
pub use security::{
    GUI_ONLY_PROTECTED_EXACT_POINTERS, GUI_ONLY_PROTECTED_PREFIXES, L1FilterVerdict,
    PASSWORD_MANAGER_PROCESS_BLACKLIST, SecurityTier, detect_secret_token_pattern,
    filter_l1_sensitive_entry, is_gui_only_config_pointer, is_password_manager_process,
};
pub use tools::{
    MCP_TOOL_CATALOG, McpToolSpec, SUPPORTED_SCHEMA_DOMAINS, describe_schema, lookup_mcp_tool,
    resolve_legacy_tool_alias,
};
pub use transport::{
    ControlTransport, LoopbackControlTransport, TransportError, compact_sid_tag,
    resolve_unix_control_socket_path, resolve_windows_cli_pipe_name, sanitize_namespace_segment,
};

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mcp_catalog_has_fifteen_tools_preserving_legacy_three_and_schemas() {
        assert_eq!(MCP_TOOL_CATALOG.len(), 15);
        assert!(lookup_mcp_tool("search_files").unwrap().legacy_compatible);
        assert!(lookup_mcp_tool("search_content").unwrap().legacy_compatible);
        assert!(lookup_mcp_tool("get_index_status").unwrap().legacy_compatible);
        assert_eq!(resolve_legacy_tool_alias("search.query"), "search_files");

        for domain in SUPPORTED_SCHEMA_DOMAINS {
            let schema = describe_schema(domain).expect("domain schema must exist");
            assert!(schema.contains(domain));
        }
        assert!(describe_schema("unknown_domain").is_none());
    }

    #[test]
    fn gui_only_protection_and_error_codes_work() {
        assert!(is_gui_only_config_pointer("/externalApi/enabled"));
        assert!(is_gui_only_config_pointer("/mcp/l1ClipboardEnabled"));
        assert!(is_gui_only_config_pointer("/network/airgapMode"));
        assert!(is_gui_only_config_pointer("/clipboard/dlp/ttlSeconds"));
        assert!(is_gui_only_config_pointer("/translate/apiKey"));
        assert!(is_gui_only_config_pointer("/search/pipeToken"));
        assert!(!is_gui_only_config_pointer("/general/theme"));

        let err = ProtocolError::gui_only_protected("/network/airgapMode");
        assert_eq!(err.code, ProtocolErrorCode::GuiOnlyProtected);
        assert_eq!(err.code.as_str(), E_GUI_ONLY_PROTECTED);
    }

    #[test]
    fn l1_secret_scanner_and_password_manager_blacklist_block_leaks() {
        assert!(!filter_l1_sensitive_entry("Bearer eyJhbGciOiJIUzI1NiJ9.abcdefg1234.sig_xyz", None).is_allowed());
        assert!(!filter_l1_sensitive_entry("token=sk-proj-1234567890abcdef", None).is_allowed());
        assert!(!filter_l1_sensitive_entry("aws=AKIAIOSFODNN7EXAMPLE", None).is_allowed());
        assert!(!filter_l1_sensitive_entry("-----BEGIN PRIVATE KEY-----\nMIIE...", None).is_allowed());
        assert!(!filter_l1_sensitive_entry("ghp_1234567890abcdefghij", None).is_allowed());
        assert!(filter_l1_sensitive_entry("hello normal clipboard text", None).is_allowed());

        let pm = filter_l1_sensitive_entry("normal looking text", Some(r"C:\Program Files\KeePass\KeePass.exe"));
        assert!(matches!(pm, L1FilterVerdict::BlockedPasswordManager(_)));
        assert!(is_password_manager_process("Bitwarden.exe"));
        assert!(is_password_manager_process("1Password.exe"));
        assert!(is_password_manager_process("CredentialUIBroker.exe"));
        assert!(!is_password_manager_process("notepad.exe"));
    }

    #[test]
    fn l3_approval_queue_enforces_limit_5_and_500ms_calmdown() {
        let mut q = ApprovalDraftQueue::new();
        for i in 0..5 {
            let d = PendingActionDraft::new(
                format!("draft-{i}"),
                1000,
                format!("tr-{i}"),
                "run script",
                vec![ProposedAction {
                    kind: "lua".to_string(),
                    target: "clean".to_string(),
                    command_preview: "clean_temp()".to_string(),
                    risk_note: "modifies temp dir".to_string(),
                }],
                10_000,
            );
            q.enqueue(d, 10_000).unwrap();
        }
        // 第 6 个必须被拒并返回 E_APPROVAL_QUEUE_FULL
        let extra = PendingActionDraft::new("draft-5", 1000, "tr-5", "extra", vec![], 10_000);
        let full_err = q.enqueue(extra, 10_000).unwrap_err();
        assert_eq!(full_err.code, ProtocolErrorCode::ApprovalQueueFull);

        // 500ms 冷静期内不允许批准
        let calm_err = q.approve("draft-0", 10_300).unwrap_err();
        assert_eq!(calm_err.code, ProtocolErrorCode::ApprovalCalmdownActive);

        // 冷静期结束后允许批准
        let approved = q.approve("draft-0", 10_500).unwrap();
        assert_eq!(approved.status, ApprovalDraftStatus::Approved);
        // 腾出 1 个名额后可继续入队
        let extra2 = PendingActionDraft::new("draft-5", 1000, "tr-5", "extra", vec![], 10_600);
        q.enqueue(extra2, 10_600).unwrap();
    }

    #[test]
    fn envelope_and_transport_naming_work_cross_platform() {
        let req = ControlRequest::query(1, "search", "search_files", "{\"query\":\"abc\"}")
            .with_trace_id("tr-cli-1")
            .with_dry_run(true);
        let json = req.to_wire_json();
        assert!(json.contains("\"traceId\":\"tr-cli-1\""));
        assert!(json.contains("\"dryRun\":true"));

        let pipe = resolve_windows_cli_pipe_name("Tools3000RustDev", 2, "S-1-5-21-1-2-3-1001");
        assert!(pipe.starts_with(r"\\.\pipe\Tools3000RustDev_cli_s2_u"));

        let uds = resolve_unix_control_socket_path(Some("/run/user/1000"), 1000, "Tools3000");
        assert_eq!(uds.to_string_lossy().replace('\\', "/"), "/run/user/1000/tools3000/Tools3000.sock");

        let offline = LoopbackControlTransport::new("mock", false, |_| unreachable!());
        assert!(!offline.is_host_online());
        assert!(matches!(offline.send_request(&req), Err(TransportError::HostOffline)));
    }
}
