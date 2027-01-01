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

/// L3 非阻塞人类审批草案（队列上限 5、500ms 冷静延迟、自动 TTL 过期与目标/摘要绑定）。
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
    #[cfg_attr(feature = "serde", serde(default))]
    pub bound_workflow_id: Option<String>,
    #[cfg_attr(feature = "serde", serde(default))]
    pub bound_payload_hash: Option<String>,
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
            bound_workflow_id: None,
            bound_payload_hash: None,
        }
    }

    /// 绑定目标工作流 ID 与规范参数摘要，防止跨工作流越权或参数篡改重放。
    pub fn with_binding(
        mut self,
        workflow_id: impl Into<String>,
        payload_hash: impl Into<String>,
    ) -> Self {
        let wf = workflow_id.into();
        let ph = payload_hash.into();
        self.bound_workflow_id = if wf.trim().is_empty() {
            None
        } else {
            Some(wf.trim().to_string())
        };
        self.bound_payload_hash = if ph.trim().is_empty() {
            None
        } else {
            Some(ph.trim().to_string())
        };
        self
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

    /// 原子校验并一次性消费已批准的 L3 草案（校验 `Approved && !expired`、`bound_workflow_id`/非泛化动作目标与 `bound_payload_hash`，成功后立即置为 `Executed` 防 120s 重放）。
    pub fn consume_approved_draft(
        &mut self,
        draft_id: &str,
        wf_id: &str,
        payload_hash: &str,
        now_ms: u64,
    ) -> Result<(), ProtocolError> {
        self.sweep_expired(now_ms);
        let idx = self
            .drafts
            .iter()
            .position(|d| d.draft_id == draft_id)
            .ok_or_else(|| {
                ProtocolError::new(
                    ProtocolErrorCode::ApprovalExpired,
                    format!("E_APPROVAL_REQUIRED: draft '{draft_id}' not found"),
                )
            })?;

        let draft = &self.drafts[idx];
        if draft.is_expired(now_ms) || draft.status == ApprovalDraftStatus::Expired {
            return Err(ProtocolError::new(
                ProtocolErrorCode::ApprovalExpired,
                format!("E_APPROVAL_REQUIRED: draft '{draft_id}' has expired"),
            ));
        }
        if draft.status != ApprovalDraftStatus::Approved {
            return Err(ProtocolError::new(
                ProtocolErrorCode::InvalidParams,
                format!(
                    "E_APPROVAL_REQUIRED: draft '{draft_id}' status is '{}' (expected 'approved')",
                    draft.status.as_str()
                ),
            ));
        }

        let norm_wf = wf_id.trim();
        if norm_wf.is_empty() || norm_wf == "workflow" {
            return Err(ProtocolError::new(
                ProtocolErrorCode::InvalidParams,
                format!("E_APPROVAL_REQUIRED: invalid target workflow id '{wf_id}'"),
            ));
        }

        if let Some(ref bound_wf) = draft.bound_workflow_id {
            if bound_wf != norm_wf {
                return Err(ProtocolError::new(
                    ProtocolErrorCode::InvalidParams,
                    format!(
                        "E_APPROVAL_REQUIRED: draft '{draft_id}' is bound to workflow '{bound_wf}', not '{norm_wf}'"
                    ),
                ));
            }
        } else if !draft.actions.is_empty() {
            let matches_action_target = draft.actions.iter().any(|a| {
                let target = a.target.trim();
                !target.is_empty() && target != "workflow" && target == norm_wf
            });
            if !matches_action_target {
                return Err(ProtocolError::new(
                    ProtocolErrorCode::InvalidParams,
                    format!(
                        "E_APPROVAL_REQUIRED: draft '{draft_id}' actions do not match workflow '{norm_wf}'"
                    ),
                ));
            }
        } else {
            return Err(ProtocolError::new(
                ProtocolErrorCode::InvalidParams,
                format!("E_APPROVAL_REQUIRED: draft '{draft_id}' has no bound workflow or actions"),
            ));
        }

        let Some(ref expected_hash) = draft.bound_payload_hash else {
            return Err(ProtocolError::new(
                ProtocolErrorCode::InvalidParams,
                format!("E_APPROVAL_REQUIRED: draft '{draft_id}' missing bound payload hash"),
            ));
        };
        if payload_hash.trim().is_empty() || expected_hash != payload_hash.trim() {
            return Err(ProtocolError::new(
                ProtocolErrorCode::InvalidParams,
                format!("E_APPROVAL_REQUIRED: payload hash mismatch for draft '{draft_id}'"),
            ));
        }

        self.drafts[idx].status = ApprovalDraftStatus::Executed;
        Ok(())
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    fn sample_action(target: &str) -> ProposedAction {
        ProposedAction {
            kind: "workflow".to_string(),
            target: target.to_string(),
            command_preview: "run()".to_string(),
            risk_note: "test".to_string(),
        }
    }

    #[test]
    fn consume_approved_draft_enforces_single_use_and_bindings() {
        let mut q = ApprovalDraftQueue::new();
        let d = PendingActionDraft::new(
            "d-1",
            100,
            "tr-1",
            "run wf",
            vec![sample_action("wf.clean")],
            1_000,
        )
        .with_binding("wf.clean", "hash-abc");
        q.enqueue(d, 1_000).unwrap();

        // PendingApproval 不可消费
        assert!(q.consume_approved_draft("d-1", "wf.clean", "hash-abc", 1_600).is_err());

        // 冷静期后批准
        q.approve("d-1", 1_600).unwrap();

        // 工作流不匹配拒绝（且不消耗状态）
        assert!(q.consume_approved_draft("d-1", "wf.evil", "hash-abc", 1_700).is_err());
        // 参数哈希不匹配拒绝（且不消耗状态）
        assert!(q.consume_approved_draft("d-1", "wf.clean", "hash-tampered", 1_700).is_err());

        // 合法首次消费成功并置 Executed
        q.consume_approved_draft("d-1", "wf.clean", "hash-abc", 1_700).unwrap();
        assert_eq!(q.status_of("d-1", 1_700).unwrap().status, ApprovalDraftStatus::Executed);

        // 120s 内二次重放必被拒
        assert!(q.consume_approved_draft("d-1", "wf.clean", "hash-abc", 2_000).is_err());
    }

    #[test]
    fn consume_approved_draft_forbids_generic_workflow_fallback_target_and_missing_hash() {
        let mut q = ApprovalDraftQueue::new();
        // 无 bound_workflow_id 且 action.target 为泛化 "workflow"，虽有 hash 也必须拒绝匹配 "workflow" 或任意 wf_id
        let d_generic = PendingActionDraft::new(
            "d-gen",
            100,
            "tr-2",
            "generic",
            vec![sample_action("workflow")],
            1_000,
        )
        .with_binding("", "hash-1");
        q.enqueue(d_generic, 1_000).unwrap();
        q.approve("d-gen", 1_600).unwrap();
        assert!(q.consume_approved_draft("d-gen", "workflow", "hash-1", 1_700).is_err());
        assert!(q.consume_approved_draft("d-gen", "wf.real", "hash-1", 1_700).is_err());

        // 缺 bound_payload_hash 必拒
        let d_no_hash = PendingActionDraft::new(
            "d-nohash",
            100,
            "tr-3",
            "no hash",
            vec![sample_action("wf.real")],
            1_000,
        );
        q.enqueue(d_no_hash, 1_000).unwrap();
        q.approve("d-nohash", 1_600).unwrap();
        assert!(q.consume_approved_draft("d-nohash", "wf.real", "hash-1", 1_700).is_err());
    }
}
