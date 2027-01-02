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
pub mod windowkit;
pub mod wire;

pub use approval::{ApprovalDraftQueue, ApprovalDraftStatus, PendingActionDraft, ProposedAction};
pub use constants::{
    CLI_EXE_NAME, CLI_PIPE_CHANNEL_TAG, DEFAULT_L3_DRAFT_TTL_MS, EXTENDED_PAYLOAD_EXACT_METHODS,
    FRAME_HEADER_SIZE, GPUI_HOST_EXE_NAME, HOST_CORE_EXE_NAME, KERNEL_AUTH_PIPE_NAME,
    L1_MAX_INSPECT_BYTES, L3_APPROVAL_CALMDOWN_MS, MAX_CLI_REQUEST_BYTES,
    MAX_CONTROL_FRAME_BYTES, MAX_DIALOG_PRIORITIES, MAX_EXTENDED_BRIDGE_BYTES,
    MAX_PENDING_L3_DRAFTS, MAX_REQUEST_FRAME_BYTES, MAX_SEARCH_QUERY_UTF8_BYTES,
    MAX_SEARCH_RESPONSE_FRAME_BYTES, MAX_UI_FRAME_BYTES, MCP_PROTOCOL_VERSION, MCP_SERVER_NAME,
    OVERLAY_HOST_EXE_NAME, PICASA_VIEWER_EXE_NAME, PIPE_IO_CHUNK_BYTES, PIPE_KERNEL_BUFFER_BYTES,
    PIPE_TOKEN_HEX_LENGTH, PROTOCOL_VERSION, SEARCH_SERVICE_EXE_NAME, TOKEN_PIPE_PREFIX,
    UDS_SOCKET_EXTENSION, USER_SID_PIPE_PREFIX, WINDOW_KIT_EXE_NAME, WORKER_EXE_NAME,
};
pub use envelope::{ControlEnvelopeKind, ControlRequest, ControlResponse, push_json_str};
pub use error::{
    E_AIRGAP_BLOCKED, E_APPROVAL_CALMDOWN_ACTIVE, E_APPROVAL_EXPIRED, E_APPROVAL_QUEUE_FULL,
    E_DRY_RUN_UNSUPPORTED, E_EXTERNAL_API_DISABLED, E_GUI_ONLY_PROTECTED, E_HOST_OFFLINE,
    E_INVALID_PARAMS, E_L1_DISABLED, E_POLICY_LOCKED, E_SENSITIVE_REDACTED, E_TRANSPORT_IO,
    E_UNKNOWN_TOOL, ProtocolError, ProtocolErrorCode,
};
pub use security::{
    GUI_ONLY_PROTECTED_DOMAIN_ANCESTORS, GUI_ONLY_PROTECTED_EXACT_POINTERS,
    GUI_ONLY_PROTECTED_PREFIXES, L1FilterVerdict, PASSWORD_MANAGER_PROCESS_BLACKLIST,
    SecurityTier, detect_secret_token_pattern, filter_l1_sensitive_entry,
    is_gui_only_config_pointer, is_gui_only_or_ancestor_pointer, is_password_manager_process,
};
pub use tools::{
    MCP_TOOL_CATALOG, McpToolSpec, SUPPORTED_SCHEMA_DOMAINS, describe_schema, lookup_mcp_tool,
    resolve_legacy_tool_alias,
};
pub use transport::{
    ControlTransport, LoopbackControlTransport, TransportError, compact_sid_tag,
    resolve_unix_control_socket_path, resolve_windows_cli_pipe_name, sanitize_namespace_segment,
};
pub use windowkit::{
    WK_ACTION_APPLY_LAYOUT_BY_ID, WK_ACTION_APPLY_LAYOUT_HOTKEY_DIGIT,
    WK_ACTION_CAPTURE_WORKSPACE, WK_ACTION_IMPORT_POWERTOYS_ZONES, WK_ACTION_LAUNCH_WORKSPACE,
    WK_ACTION_LAUNCH_WORKSPACE_ITEM, WK_ACTION_MINIMIZE_TO_TRAY, WK_ACTION_MOVE_NEXT_MONITOR,
    WK_ACTION_MOVE_NEXT_ZONE, WK_ACTION_MOVE_PREV_ZONE, WK_ACTION_MOVE_ZONE_INDEX,
    WK_ACTION_OPACITY_DOWN, WK_ACTION_OPACITY_RESET, WK_ACTION_OPACITY_UP,
    WK_ACTION_OPEN_LAYOUT_EDITOR, WK_ACTION_OPEN_LAYOUT_EDITOR_DIRECT,
    WK_ACTION_OPEN_QUICK_SWITCH, WK_ACTION_OPEN_WORKSPACE_HUB, WK_ACTION_PREVIEW_BORDER_STYLE,
    WK_ACTION_QUERY_MONITORS, WK_ACTION_QUERY_RUNTIME_STATS, WK_ACTION_RESCUE_OFFSCREEN,
    WK_ACTION_RESTORE_ALL_TRAY, WK_ACTION_RESTORE_FROM_ZONE, WK_ACTION_SHOW_ZONES_PREVIEW,
    WK_ACTION_START_WORKSPACE_CAPTURE, WK_ACTION_TOGGLE_ALWAYS_ON_TOP,
    WK_ACTION_UNPIN_ALL_ALWAYS_ON_TOP, WindowKitFeatures,
    has_any_active_feature, resolve_action_code,
};
#[cfg(feature = "serde")]
pub use wire::HostEnvelope;
pub use wire::{
    FrameLimit, FramingError, HostPipeArgs, decode_frame_header, encode_frame,
    encode_frame_header, fits_in_frame, parse_host_pipe_args, read_frame, read_utf8_frame,
    should_handoff_foreground_for_rpc, write_frame, write_utf8_frame,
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
        assert!(!filter_l1_sensitive_entry(concat!("token=sk-", "proj-1234567890abcdef"), None).is_allowed());
        assert!(!filter_l1_sensitive_entry(concat!("aws=AKIA", "IOSFODNN7EXAMPLE"), None).is_allowed());
        assert!(!filter_l1_sensitive_entry(concat!("-----BEGIN ", "PRIVATE KEY-----\nMIIE..."), None).is_allowed());
        assert!(!filter_l1_sensitive_entry(concat!("ghp_", "1234567890abcdefghij"), None).is_allowed());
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
        assert_eq!(PROTOCOL_VERSION, env!("CARGO_PKG_VERSION"));
    }
}
