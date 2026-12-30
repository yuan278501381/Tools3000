//! L3 高危动作审批草案 (`PendingActionDraft`) 与防轰炸/冷静期队列。

use crate::constants::{DEFAULT_L3_DRAFT_TTL_MS, L3_APPROVAL_CALMDOWN_MS, MAX_PENDING_L3_DRAFTS};
use crate::error::{ProtocolError, ProtocolErrorCode};

/// L3 草案审批状态。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub enum ApprovalDraftStatus {
    PendingApproval,
    Approved,
    Rejected,
    Expired,
    Executed,
}

impl ApprovalDraftStatus {
    pub const fn as_str(self) -> &'static str {
        match self {
            Self::PendingApproval => "pending_approval",
            Self::Approved => "approved",
            Self::Rejected => "rejected",
            Self::Expired => "expired",
            Self::Executed => "executed",
        }
    }
}

/// 单个待人类确认的高危动作条目。
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct ProposedAction {
    pub kind: String,
    pub target: String,
    pub command_preview: String,
    pub risk_note: String,
}

/// L3 非阻塞人类审批草案（队列上限 5、500ms 冷静延迟、自动 TTL 过期）。
#[derive(Debug, Clone, PartialEq, Eq)]
#[cfg_attr(feature = "serde", derive(serde::Serialize, serde::Deserialize))]
pub struct PendingActionDraft {
    pub draft_id: String,
    pub caller_pid: u32,
    pub trace_id: String,
    pub summary: String,
    pub actions: Vec<ProposedAction>,
    pub created_at_ms: u64,
    pub calmdown_until_ms: u64,
    pub expires_at_ms: u64,
    pub status: ApprovalDraftStatus,
}

impl PendingActionDraft {
    pub fn new(
        draft_id: impl Into<String>,
        caller_pid: u32,
        trace_id: impl Into<String>,
        summary: impl Into<String>,
        actions: Vec<ProposedAction>,
        now_ms: u64,
    ) -> Self {
        Self {
            draft_id: draft_id.into(),
            caller_pid,
            trace_id: trace_id.into(),
            summary: summary.into(),
            actions,
            created_at_ms: now_ms,
            calmdown_until_ms: now_ms.saturating_add(L3_APPROVAL_CALMDOWN_MS),
            expires_at_ms: now_ms.saturating_add(DEFAULT_L3_DRAFT_TTL_MS),
            status: ApprovalDraftStatus::PendingApproval,
        }
    }

    /// 检查当前是否仍处于 500ms 防误触冷静期内。
    #[inline]
    pub const fn is_in_calmdown(&self, now_ms: u64) -> bool {
        now_ms < self.calmdown_until_ms
    }

    /// 检查草案是否已超时过期。
    #[inline]
    pub const fn is_expired(&self, now_ms: u64) -> bool {
        now_ms >= self.expires_at_ms
    }
}

/// 有界 L3 待审批草案队列（上限 `MAX_PENDING_L3_DRAFTS = 5`）。
#[derive(Debug, Default)]
pub struct ApprovalDraftQueue {
    drafts: Vec<PendingActionDraft>,
}

impl ApprovalDraftQueue {
    pub fn new() -> Self {
        Self { drafts: Vec::new() }
    }

    /// 清理过期待审批状态并统计当前仍处于 `PendingApproval` 状态的草案数量。
    pub fn sweep_expired(&mut self, now_ms: u64) {
        for draft in &mut self.drafts {
            if draft.status == ApprovalDraftStatus::PendingApproval && draft.is_expired(now_ms) {
                draft.status = ApprovalDraftStatus::Expired;
            }
        }
        // 有界保留最近已完结记录（最多 32 条），防止状态查询无限涨内存
        if self.drafts.len() > 32 {
            let excess = self.drafts.len() - 32;
            let mut removed = 0usize;
            self.drafts.retain(|d| {
                if removed < excess && d.status != ApprovalDraftStatus::PendingApproval {
                    removed += 1;
                    false
                } else {
                    true
                }
            });
        }
    }

    pub fn pending_count(&mut self, now_ms: u64) -> usize {
        self.sweep_expired(now_ms);
        self.drafts
            .iter()
            .filter(|d| d.status == ApprovalDraftStatus::PendingApproval)
            .count()
    }

    /// 入队一条新 L3 草案；若当前待审批数已达上限 5，返回 `E_APPROVAL_QUEUE_FULL`。
    pub fn enqueue(&mut self, draft: PendingActionDraft, now_ms: u64) -> Result<(), ProtocolError> {
        if self.pending_count(now_ms) >= MAX_PENDING_L3_DRAFTS {
            return Err(ProtocolError::approval_queue_full(MAX_PENDING_L3_DRAFTS));
        }
        self.drafts.push(draft);
        Ok(())
    }

    /// 人类点击“批准”：严格校验过期与 500ms 防误触冷静延迟。
    pub fn approve(&mut self, draft_id: &str, now_ms: u64) -> Result<&PendingActionDraft, ProtocolError> {
        self.sweep_expired(now_ms);
        let idx = self
            .drafts
            .iter()
            .position(|d| d.draft_id == draft_id)
            .ok_or_else(|| {
                ProtocolError::new(
                    ProtocolErrorCode::ApprovalExpired,
                    format!("draft '{draft_id}' not found"),
                )
            })?;

        let draft = &mut self.drafts[idx];
        match draft.status {
            ApprovalDraftStatus::PendingApproval => {
                if draft.is_in_calmdown(now_ms) {
                    return Err(ProtocolError::new(
                        ProtocolErrorCode::ApprovalCalmdownActive,
                        format!(
                            "L3 approval calm-down ({L3_APPROVAL_CALMDOWN_MS}ms) still active for '{draft_id}'"
                        ),
                    ));
                }
                draft.status = ApprovalDraftStatus::Approved;
                Ok(&self.drafts[idx])
            }
            ApprovalDraftStatus::Expired => Err(ProtocolError::new(
                ProtocolErrorCode::ApprovalExpired,
                format!("draft '{draft_id}' has expired"),
            )),
            other => Err(ProtocolError::new(
                ProtocolErrorCode::InvalidParams,
                format!("draft '{draft_id}' is already in state {}", other.as_str()),
            )),
        }
    }

    /// 人类拒绝草案。
    pub fn reject(&mut self, draft_id: &str, now_ms: u64) -> Result<(), ProtocolError> {
        self.sweep_expired(now_ms);
        let draft = self
            .drafts
            .iter_mut()
            .find(|d| d.draft_id == draft_id)
            .ok_or_else(|| {
                ProtocolError::new(
                    ProtocolErrorCode::ApprovalExpired,
                    format!("draft '{draft_id}' not found"),
                )
            })?;
        if draft.status != ApprovalDraftStatus::PendingApproval {
            return Err(ProtocolError::new(
                ProtocolErrorCode::InvalidParams,
                format!("draft '{draft_id}' cannot be rejected in current state"),
            ));
        }
        draft.status = ApprovalDraftStatus::Rejected;
        Ok(())
    }

    /// 查询草案状态（供 MCP/CLI `workflow_approval_status` 非阻塞轮询）。
    pub fn status_of(&mut self, draft_id: &str, now_ms: u64) -> Option<&PendingActionDraft> {
        self.sweep_expired(now_ms);
        self.drafts.iter().find(|d| d.draft_id == draft_id)
    }
}
