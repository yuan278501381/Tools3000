//! 统一协议错误码与错误载体。

use std::fmt;

/// 受保护的 GUI 专属配置项禁止 CLI/MCP 修改。
pub const E_GUI_ONLY_PROTECTED: &str = "E_GUI_ONLY_PROTECTED";
/// 受企业 GPO/MDM 策略锁定的配置项禁止修改。
pub const E_POLICY_LOCKED: &str = "E_POLICY_LOCKED";
/// 主宿主 `Tools3000.exe` 离线且未传 `--launch`。
pub const E_HOST_OFFLINE: &str = "E_HOST_OFFLINE";
/// L3 待审批动作队列已满（上限 5 条）。
pub const E_APPROVAL_QUEUE_FULL: &str = "E_APPROVAL_QUEUE_FULL";
/// 外部控制接口未开启。
pub const E_EXTERNAL_API_DISABLED: &str = "E_EXTERNAL_API_DISABLED";
/// L1 敏感只读通道未在 GUI 显式开启。
pub const E_L1_DISABLED: &str = "E_L1_DISABLED";
/// 断网模式 (`network.airgap_mode`) 阻断在线操作。
pub const E_AIRGAP_BLOCKED: &str = "E_AIRGAP_BLOCKED";
/// 请求参数校验失败。
pub const E_INVALID_PARAMS: &str = "E_INVALID_PARAMS";
/// 命中敏感凭证规则并被硬过滤拦截。
pub const E_SENSITIVE_REDACTED: &str = "E_SENSITIVE_REDACTED";
/// 未知 MCP 工具或领域方法。
pub const E_UNKNOWN_TOOL: &str = "E_UNKNOWN_TOOL";
/// 当前工具不支持 `--dry-run` 或缺必需参数。
pub const E_DRY_RUN_UNSUPPORTED: &str = "E_DRY_RUN_UNSUPPORTED";
/// L3 审批草案不存在或已过期。
pub const E_APPROVAL_EXPIRED: &str = "E_APPROVAL_EXPIRED";
/// L3 审批弹窗仍处于 500ms 防误触冷静期内。
pub const E_APPROVAL_CALMDOWN_ACTIVE: &str = "E_APPROVAL_CALMDOWN_ACTIVE";
/// 传输层连接或读写失败。
pub const E_TRANSPORT_IO: &str = "E_TRANSPORT_IO";

/// 强类型协议错误码枚举。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ProtocolErrorCode {
    GuiOnlyProtected,
    PolicyLocked,
    HostOffline,
    ApprovalQueueFull,
    ExternalApiDisabled,
    L1Disabled,
    AirgapBlocked,
    InvalidParams,
    SensitiveRedacted,
    UnknownTool,
    DryRunUnsupported,
    ApprovalExpired,
    ApprovalCalmdownActive,
    TransportIo,
}

impl ProtocolErrorCode {
    /// 返回稳定标准化字符串错误码。
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::GuiOnlyProtected => E_GUI_ONLY_PROTECTED,
            Self::PolicyLocked => E_POLICY_LOCKED,
            Self::HostOffline => E_HOST_OFFLINE,
            Self::ApprovalQueueFull => E_APPROVAL_QUEUE_FULL,
            Self::ExternalApiDisabled => E_EXTERNAL_API_DISABLED,
            Self::L1Disabled => E_L1_DISABLED,
            Self::AirgapBlocked => E_AIRGAP_BLOCKED,
            Self::InvalidParams => E_INVALID_PARAMS,
            Self::SensitiveRedacted => E_SENSITIVE_REDACTED,
            Self::UnknownTool => E_UNKNOWN_TOOL,
            Self::DryRunUnsupported => E_DRY_RUN_UNSUPPORTED,
            Self::ApprovalExpired => E_APPROVAL_EXPIRED,
            Self::ApprovalCalmdownActive => E_APPROVAL_CALMDOWN_ACTIVE,
            Self::TransportIo => E_TRANSPORT_IO,
        }
    }

    /// 从标准化字符串解析错误码。
    pub fn parse(raw: &str) -> Option<Self> {
        match raw.trim() {
            E_GUI_ONLY_PROTECTED => Some(Self::GuiOnlyProtected),
            E_POLICY_LOCKED => Some(Self::PolicyLocked),
            E_HOST_OFFLINE => Some(Self::HostOffline),
            E_APPROVAL_QUEUE_FULL => Some(Self::ApprovalQueueFull),
            E_EXTERNAL_API_DISABLED => Some(Self::ExternalApiDisabled),
            E_L1_DISABLED => Some(Self::L1Disabled),
            E_AIRGAP_BLOCKED => Some(Self::AirgapBlocked),
            E_INVALID_PARAMS => Some(Self::InvalidParams),
            E_SENSITIVE_REDACTED => Some(Self::SensitiveRedacted),
            E_UNKNOWN_TOOL => Some(Self::UnknownTool),
            E_DRY_RUN_UNSUPPORTED => Some(Self::DryRunUnsupported),
            E_APPROVAL_EXPIRED => Some(Self::ApprovalExpired),
            E_APPROVAL_CALMDOWN_ACTIVE => Some(Self::ApprovalCalmdownActive),
            E_TRANSPORT_IO => Some(Self::TransportIo),
            _ => None,
        }
    }
}

impl fmt::Display for ProtocolErrorCode {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        f.write_str(self.as_str())
    }
}

/// 协议错误对象。
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ProtocolError {
    pub code: ProtocolErrorCode,
    pub message: String,
    pub detail: Option<String>,
}

impl ProtocolError {
    pub fn new(code: ProtocolErrorCode, message: impl Into<String>) -> Self {
        Self {
            code,
            message: message.into(),
            detail: None,
        }
    }

    pub fn with_detail(mut self, detail: impl Into<String>) -> Self {
        self.detail = Some(detail.into());
        self
    }

    pub fn gui_only_protected(target: &str) -> Self {
        Self::new(
            ProtocolErrorCode::GuiOnlyProtected,
            format!("setting '{target}' is GUI-only protected and cannot be modified via CLI/MCP"),
        )
    }

    pub fn policy_locked(pointer: &str) -> Self {
        Self::new(
            ProtocolErrorCode::PolicyLocked,
            format!("setting '{pointer}' is locked by enterprise GPO/MDM policy"),
        )
    }

    pub fn host_offline() -> Self {
        Self::new(
            ProtocolErrorCode::HostOffline,
            "Tools3000 host process is offline (pass --launch to start if permitted)",
        )
    }

    pub fn approval_queue_full(limit: usize) -> Self {
        Self::new(
            ProtocolErrorCode::ApprovalQueueFull,
            format!("L3 approval queue is full (max {limit} pending drafts)"),
        )
    }
}

impl fmt::Display for ProtocolError {
    fn fmt(&self, f: &mut fmt::Formatter<'_>) -> fmt::Result {
        write!(f, "[{}] {}", self.code, self.message)
    }
}

impl std::error::Error for ProtocolError {}
