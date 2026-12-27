//! ~15 个高内聚 MCP 领域工具清单、旧 3 工具向后兼容映射与 `describe_schema(domain)` 契约。

use crate::security::SecurityTier;

/// MCP 工具规格定义（单一事实源）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct McpToolSpec {
    pub name: &'static str,
    pub domain: &'static str,
    pub tier: SecurityTier,
    pub gui_only_guarded: bool,
    pub supports_dry_run: bool,
    pub read_only: bool,
    pub legacy_compatible: bool,
    pub description: &'static str,
}

/// 全量 15 个高内聚 MCP 工具清单（严格保留旧 `search_files` / `search_content` / `get_index_status`）。
pub const MCP_TOOL_CATALOG: &[McpToolSpec] = &[
    McpToolSpec {
        name: "search_files",
        domain: "search",
        tier: SecurityTier::L0,
        gui_only_guarded: false,
        supports_dry_run: false,
        read_only: true,
        legacy_compatible: true,
        description: "Search local Windows files and directories via Tools3000 NTFS MFT index.",
    },
    McpToolSpec {
        name: "search_content",
        domain: "search",
        tier: SecurityTier::L0,
        gui_only_guarded: false,
        supports_dry_run: false,
        read_only: true,
        legacy_compatible: true,
        description: "Search inside local text, source code, and Office/PDF/OFD documents with bounded UTF-8 snippets.",
    },
    McpToolSpec {
        name: "get_index_status",
        domain: "search",
        tier: SecurityTier::L0,
        gui_only_guarded: false,
        supports_dry_run: false,
        read_only: true,
        legacy_compatible: true,
        description: "Query NTFS search service status, indexed volumes, and record count without waking an idle DEMAND_START service by default.",
    },
    McpToolSpec {
        name: "describe_schema",
        domain: "protocol",
        tier: SecurityTier::L0,
        gui_only_guarded: false,
        supports_dry_run: false,
        read_only: true,
        legacy_compatible: false,
        description: "Return detailed JSON Schema and security policy metadata for a specified Tools3000 domain or tool.",
    },
    McpToolSpec {
        name: "system_info",
        domain: "system",
        tier: SecurityTier::L0,
        gui_only_guarded: false,
        supports_dry_run: false,
        read_only: true,
        legacy_compatible: false,
        description: "Read host runtime capabilities, visual theme snapshot, airgap mode, and monitor topology.",
    },
    McpToolSpec {
        name: "config_read",
        domain: "config",
        tier: SecurityTier::L0,
        gui_only_guarded: false,
        supports_dry_run: false,
        read_only: true,
        legacy_compatible: false,
        description: "Read non-sensitive Tools3000 configuration pointers and GPO policy lock state.",
    },
    McpToolSpec {
        name: "config_write",
        domain: "config",
        tier: SecurityTier::L2,
        gui_only_guarded: true,
        supports_dry_run: true,
        read_only: false,
        legacy_compatible: false,
        description: "Update non-protected configuration pointers with schema check, rollback snapshot, and --dry-run preview.",
    },
    McpToolSpec {
        name: "config_rollback",
        domain: "config",
        tier: SecurityTier::L2,
        gui_only_guarded: true,
        supports_dry_run: true,
        read_only: false,
        legacy_compatible: false,
        description: "Restore configuration from the latest or specified config.rollback.<seq>.json snapshot.",
    },
    McpToolSpec {
        name: "todo_manage",
        domain: "todo",
        tier: SecurityTier::L2,
        gui_only_guarded: false,
        supports_dry_run: true,
        read_only: false,
        legacy_compatible: false,
        description: "Query, create, update, or complete local Tools3000 To Do items with optional dry-run preview.",
    },
    McpToolSpec {
        name: "clipboard_read",
        domain: "clipboard",
        tier: SecurityTier::L1,
        gui_only_guarded: true,
        supports_dry_run: false,
        read_only: true,
        legacy_compatible: false,
        description: "Read sanitized clipboard history entries (disabled by default; strictly filtered for tokens, keys, and password managers).",
    },
    McpToolSpec {
        name: "ocr_inspect",
        domain: "ocr",
        tier: SecurityTier::L1,
        gui_only_guarded: true,
        supports_dry_run: false,
        read_only: true,
        legacy_compatible: false,
        description: "Inspect recent OCR text results or run local OCR on an allowed image path (disabled by default; token-filtered).",
    },
    McpToolSpec {
        name: "capture_control",
        domain: "capture",
        tier: SecurityTier::L2,
        gui_only_guarded: false,
        supports_dry_run: true,
        read_only: false,
        legacy_compatible: false,
        description: "Query capture/recording/pin status or trigger bounded local capture actions.",
    },
    McpToolSpec {
        name: "window_manage",
        domain: "window_manager",
        tier: SecurityTier::L2,
        gui_only_guarded: false,
        supports_dry_run: true,
        read_only: false,
        legacy_compatible: false,
        description: "List open windows, monitors, and layouts or perform safe snap/workspace actions.",
    },
    McpToolSpec {
        name: "workflow_propose",
        domain: "workflow",
        tier: SecurityTier::L3,
        gui_only_guarded: true,
        supports_dry_run: true,
        read_only: false,
        legacy_compatible: false,
        description: "Propose a privileged workflow/Lua/shell action as a non-blocking PendingActionDraft requiring explicit human UI approval.",
    },
    McpToolSpec {
        name: "workflow_approval_status",
        domain: "workflow",
        tier: SecurityTier::L0,
        gui_only_guarded: false,
        supports_dry_run: false,
        read_only: true,
        legacy_compatible: false,
        description: "Poll the approval status of an L3 PendingActionDraft by draftId.",
    },
];

/// 支持 `describe_schema` 查询的标准领域清单。
pub const SUPPORTED_SCHEMA_DOMAINS: &[&str] = &[
    "protocol",
    "search",
    "system",
    "config",
    "todo",
    "clipboard",
    "ocr",
    "capture",
    "window_manager",
    "workflow",
];

/// 按名称或历史别名解析 MCP 工具规格（完整保留 `search_files`/`search_content`/`get_index_status`）。
pub fn lookup_mcp_tool(name_or_alias: &str) -> Option<&'static McpToolSpec> {
    let canonical = resolve_legacy_tool_alias(name_or_alias);
    MCP_TOOL_CATALOG.iter().find(|t| t.name == canonical)
}

/// 将旧版或点分 RPC 风格名称映射至规范 MCP 工具名。
pub fn resolve_legacy_tool_alias(name: &str) -> &str {
    match name.trim() {
        "search_files" | "search.query" => "search_files",
        "search_content" | "search.content" => "search_content",
        "get_index_status" | "search.getServiceStatus" => "get_index_status",
        "describe_schema" | "protocol.describeSchema" => "describe_schema",
        "system_info" | "system.getRuntimeCapabilities" => "system_info",
        "config_read" | "config.get" => "config_read",
        "config_write" | "config.set" => "config_write",
        "config_rollback" | "config.rollback" => "config_rollback",
        "todo_manage" => "todo_manage",
        "clipboard_read" => "clipboard_read",
        "ocr_inspect" => "ocr_inspect",
        "capture_control" => "capture_control",
        "window_manage" => "window_manage",
        "workflow_propose" => "workflow_propose",
        "workflow_approval_status" => "workflow_approval_status",
        other => other,
    }
}

/// 按领域名或工具名返回结构化 JSON Schema（供 MCP `describe_schema` 按需懒加载参数定义）。
pub fn describe_schema(domain_or_tool: &str) -> Option<&'static str> {
    match domain_or_tool.trim() {
        "protocol" | "describe_schema" => Some(SCHEMA_PROTOCOL),
        "search" | "search_files" | "search_content" | "get_index_status" => Some(SCHEMA_SEARCH),
        "system" | "system_info" => Some(SCHEMA_SYSTEM),
        "config" | "config_read" | "config_write" | "config_rollback" => Some(SCHEMA_CONFIG),
        "todo" | "todo_manage" => Some(SCHEMA_TODO),
        "clipboard" | "clipboard_read" => Some(SCHEMA_CLIPBOARD),
        "ocr" | "ocr_inspect" => Some(SCHEMA_OCR),
        "capture" | "capture_control" => Some(SCHEMA_CAPTURE),
        "window_manager" | "window_manage" => Some(SCHEMA_WINDOW_MANAGER),
        "workflow" | "workflow_propose" | "workflow_approval_status" => Some(SCHEMA_WORKFLOW),
        _ => None,
    }
}

const SCHEMA_PROTOCOL: &str = r#"{"domain":"protocol","tier":"L0","tools":{"describe_schema":{"type":"object","properties":{"domain":{"type":"string","enum":["protocol","search","system","config","todo","clipboard","ocr","capture","window_manager","workflow"]}},"required":["domain"]}}}"#;

const SCHEMA_SEARCH: &str = r#"{"domain":"search","tier":"L0","tools":{"search_files":{"type":"object","properties":{"query":{"type":"string"},"scope":{"type":"string"},"extensions":{"type":"array","items":{"type":"string"}},"limit":{"type":"integer","minimum":1,"maximum":200},"include_content_matches":{"type":"boolean"},"case_sensitive":{"type":"boolean"},"match_path":{"type":"boolean"}},"required":["query"]},"search_content":{"type":"object","properties":{"query":{"type":"string"},"scope":{"type":"string"},"extensions":{"type":"array","items":{"type":"string"}},"limit":{"type":"integer","minimum":1,"maximum":100},"max_snippet_chars":{"type":"integer","minimum":40,"maximum":1200},"case_sensitive":{"type":"boolean"}},"required":["query"]},"get_index_status":{"type":"object","properties":{"start_if_stopped":{"type":"boolean"}}}}}"#;

const SCHEMA_SYSTEM: &str = r#"{"domain":"system","tier":"L0","tools":{"system_info":{"type":"object","properties":{"include_monitors":{"type":"boolean"},"include_capabilities":{"type":"boolean"},"include_theme":{"type":"boolean"}}}}}"#;

const SCHEMA_CONFIG: &str = r#"{"domain":"config","tiers":{"config_read":"L0","config_write":"L2","config_rollback":"L2"},"guiOnlyProtectedPrefixes":["/externalApi","/mcp","/security","/audit","/privacy","/policy","/network/airgapMode","/clipboard/dlp"],"tools":{"config_read":{"type":"object","properties":{"pointer":{"type":"string"}},"required":["pointer"]},"config_write":{"type":"object","properties":{"pointer":{"type":"string"},"value":{},"dry_run":{"type":"boolean"}},"required":["pointer","value"]},"config_rollback":{"type":"object","properties":{"seq":{"type":"integer"},"dry_run":{"type":"boolean"}}}}}"#;

const SCHEMA_TODO: &str = r#"{"domain":"todo","tier":"L2","tools":{"todo_manage":{"type":"object","properties":{"action":{"type":"string","enum":["list","add","complete","update","delete"]},"id":{"type":"string"},"title":{"type":"string"},"due":{"type":"string"},"dry_run":{"type":"boolean"}},"required":["action"]}}}"#;

const SCHEMA_CLIPBOARD: &str = r#"{"domain":"clipboard","tier":"L1","defaultEnabled":false,"secretHardFilter":true,"tools":{"clipboard_read":{"type":"object","properties":{"limit":{"type":"integer","minimum":1,"maximum":20},"include_metadata":{"type":"boolean"}}}}}"#;

const SCHEMA_OCR: &str = r#"{"domain":"ocr","tier":"L1","defaultEnabled":false,"secretHardFilter":true,"tools":{"ocr_inspect":{"type":"object","properties":{"action":{"type":"string","enum":["latest","recognize_file"]},"path":{"type":"string"}},"required":["action"]}}}"#;

const SCHEMA_CAPTURE: &str = r#"{"domain":"capture","tier":"L2","tools":{"capture_control":{"type":"object","properties":{"action":{"type":"string","enum":["status","screenshot","pin_clipboard","toggle_recording"]},"region":{"type":"object"},"dry_run":{"type":"boolean"}},"required":["action"]}}}"#;

const SCHEMA_WINDOW_MANAGER: &str = r#"{"domain":"window_manager","tier":"L2","tools":{"window_manage":{"type":"object","properties":{"action":{"type":"string","enum":["list_windows","list_monitors","list_workspaces","apply_layout","rescue_offscreen"]},"layout_id":{"type":"string"},"dry_run":{"type":"boolean"}},"required":["action"]}}}"#;

const SCHEMA_WORKFLOW: &str = r#"{"domain":"workflow","tiers":{"workflow_propose":"L3","workflow_approval_status":"L0"},"maxPendingDrafts":5,"calmdownMs":500,"tools":{"workflow_propose":{"type":"object","properties":{"summary":{"type":"string"},"actions":{"type":"array","items":{"type":"object","properties":{"kind":{"type":"string"},"target":{"type":"string"},"command_preview":{"type":"string"}},"required":["kind","target","command_preview"]}},"dry_run":{"type":"boolean"}},"required":["summary","actions"]},"workflow_approval_status":{"type":"object","properties":{"draft_id":{"type":"string"}},"required":["draft_id"]}}}"#;
