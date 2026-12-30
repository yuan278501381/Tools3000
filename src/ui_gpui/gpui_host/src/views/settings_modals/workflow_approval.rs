// ─────────────────────────────────────────────────────────────────────────────
// settings_modals/workflow_approval.rs — L3 高危动作流人类 GUI 审批卡片视图
//
// 安全铁律（对齐 `crates/t3k-protocol/src/approval.rs` & SPEC 第 7.3 节）：
//   1. 展示 `draftId`、待执行动作详情列表、摘要与到期倒计时提示；
//   2. 强制执行 **500ms 防误触冷静延迟** (`L3_APPROVAL_COOLDOWN_MS = 500`)：
//      - 冷静期内禁用「确认放行执行」按钮；
//      - 冷静期内按下 `Enter` / `Space` 一律拦截，绝不允许快捷键连敲瞬间误确认；
//      - `approve_workflow_approval_draft` 二次校验系统经过时间 `< 500ms` 时拒绝发送放行 RPC；
//   3. 队列上限为 5 条待审草稿 (`MAX_PENDING_L3_DRAFTS = 5`)，超出拒绝并提示 `E_APPROVAL_QUEUE_FULL`；
//   4. 审批结果经 `workflow.approveDraft` / `workflow.rejectDraft` 回传 P1。
// ─────────────────────────────────────────────────────────────────────────────

use std::time::{Duration, Instant};

use gpui_kit::component::scroll::ScrollableElement as _;

use super::*;
use crate::typography::spx;

pub(in crate::views) const L3_APPROVAL_COOLDOWN_MS: u64 = 500;
pub(in crate::views) const MAX_PENDING_L3_DRAFTS: usize = 5;

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::views) struct WorkflowApprovalActionItem {
    pub(in crate::views) kind: String,
    pub(in crate::views) description: String,
    pub(in crate::views) target: String,
    pub(in crate::views) command: String,
    pub(in crate::views) reason: String,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(in crate::views) struct PendingWorkflowApprovalDraft {
    pub(in crate::views) draft_id: String,
    pub(in crate::views) workflow_id: String,
    pub(in crate::views) workflow_name: String,
    pub(in crate::views) summary: String,
    pub(in crate::views) actions: Vec<WorkflowApprovalActionItem>,
    pub(in crate::views) received_at: Instant,
    pub(in crate::views) expires_at_ms: Option<u64>,
}

impl PendingWorkflowApprovalDraft {
    pub(in crate::views) fn remaining_cooldown_ms(&self, now: Instant) -> u64 {
        let elapsed_ms = now
            .saturating_duration_since(self.received_at)
            .as_millis() as u64;
        L3_APPROVAL_COOLDOWN_MS.saturating_sub(elapsed_ms)
    }

    pub(in crate::views) fn is_cooldown_elapsed(&self, now: Instant) -> bool {
        self.remaining_cooldown_ms(now) == 0
    }
}

/// 解析 P1 下发的 `workflow:pendingApproval` 载荷为结构化 L3 审批草稿
pub(in crate::views) fn parse_pending_workflow_approval(
    payload: &Value,
    received_at: Instant,
) -> Option<PendingWorkflowApprovalDraft> {
    let draft_id = payload
        .get("draftId")
        .or_else(|| payload.get("draft_id"))
        .or_else(|| payload.get("id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())?
        .to_string();
    let workflow_id = payload
        .get("workflowId")
        .or_else(|| payload.get("workflow_id"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let workflow_name = payload
        .get("workflowName")
        .or_else(|| payload.get("workflow_name"))
        .or_else(|| payload.get("title"))
        .and_then(Value::as_str)
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .unwrap_or("Workflow")
        .to_string();
    let summary = payload
        .get("summary")
        .or_else(|| payload.get("reason"))
        .and_then(Value::as_str)
        .map(str::trim)
        .unwrap_or("")
        .to_string();
    let expires_at_ms = payload
        .get("expiresAtMs")
        .or_else(|| payload.get("expires_at_ms"))
        .and_then(Value::as_u64);

    let mut actions = Vec::new();
    if let Some(arr) = payload
        .get("actions")
        .or_else(|| payload.get("steps"))
        .and_then(Value::as_array)
    {
        for item in arr {
            let kind = item
                .get("kind")
                .or_else(|| item.get("type"))
                .or_else(|| item.get("actionType"))
                .and_then(Value::as_str)
                .unwrap_or("action")
                .trim()
                .to_string();
            let description = item
                .get("description")
                .or_else(|| item.get("summary"))
                .or_else(|| item.get("label"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let target = item
                .get("target")
                .or_else(|| item.get("path"))
                .or_else(|| item.get("url"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let command = item
                .get("command")
                .or_else(|| item.get("program"))
                .or_else(|| item.get("args"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let reason = item
                .get("reason")
                .or_else(|| item.get("riskReason"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            actions.push(WorkflowApprovalActionItem {
                kind,
                description,
                target,
                command,
                reason,
            });
        }
    }

    Some(PendingWorkflowApprovalDraft {
        draft_id,
        workflow_id,
        workflow_name,
        summary,
        actions,
        received_at,
        expires_at_ms,
    })
}

/// 将新审批草稿写入队列（同 `draft_id` 去重刷新并重置 500ms 冷静期；超出 5 条上限返回 `false`）
pub(in crate::views) fn enqueue_pending_workflow_approval(
    queue: &mut Vec<PendingWorkflowApprovalDraft>,
    draft: PendingWorkflowApprovalDraft,
) -> bool {
    if let Some(existing) = queue.iter_mut().find(|d| d.draft_id == draft.draft_id) {
        *existing = draft;
        return true;
    }
    if queue.len() >= MAX_PENDING_L3_DRAFTS {
        return false;
    }
    queue.push(draft);
    true
}

impl SettingsAppView {
    /// 消费来自 P1 的 `workflow:pendingApproval` 事件，弹出高危动作流人工审批卡并启动 520ms 冷静唤醒器
    pub fn enqueue_workflow_approval_payload(
        &mut self,
        payload: Value,
        cx: &mut Context<Self>,
    ) {
        let Some(draft) = parse_pending_workflow_approval(&payload, Instant::now()) else {
            return;
        };
        let draft_id = draft.draft_id.clone();
        if !enqueue_pending_workflow_approval(&mut self.pending_workflow_approvals, draft) {
            self.toast_text = Some((friendly_backend_error("E_APPROVAL_QUEUE_FULL"), true));
            cx.notify();
            return;
        }
        let should_focus_modal = matches!(
            self.active_modal,
            None | Some(ActiveModal::WorkflowApproval(_))
        );
        if should_focus_modal {
            self.active_modal = Some(ActiveModal::WorkflowApproval(draft_id.clone()));
        }
        // 在 500ms 冷静期满后准时刷新 UI，使「确认并放行执行」按钮从禁用态自动切为可点态
        cx.spawn(async move |this, cx| {
            cx.background_executor()
                .timer(Duration::from_millis(L3_APPROVAL_COOLDOWN_MS + 25))
                .await;
            let _ = this.update(cx, |_view, cx| {
                cx.notify();
            });
        })
        .detach();
        cx.notify();
    }

    /// 检查当前展示的 L3 审批弹窗是否处于 500ms 防误触冷静期内
    pub(in crate::views) fn is_active_workflow_approval_in_cooldown(&self) -> bool {
        let Some(ActiveModal::WorkflowApproval(ref draft_id)) = self.active_modal else {
            return false;
        };
        let now = Instant::now();
        self.pending_workflow_approvals
            .iter()
            .find(|d| &d.draft_id == draft_id)
            .is_some_and(|d| !d.is_cooldown_elapsed(now))
    }

    fn pop_workflow_approval_and_advance(&mut self, draft_id: &str) {
        self.pending_workflow_approvals
            .retain(|d| d.draft_id != draft_id);
        if let Some(next_id) = self
            .pending_workflow_approvals
            .first()
            .map(|d| d.draft_id.clone())
        {
            self.active_modal = Some(ActiveModal::WorkflowApproval(next_id));
        } else if matches!(self.active_modal, Some(ActiveModal::WorkflowApproval(_))) {
            self.active_modal = None;
        }
    }

    /// 人类确认批准高危动作流草稿（严格校验 500ms 防误触冷静期后再向 P1 回传）
    pub(in crate::views) fn approve_workflow_approval_draft(
        &mut self,
        draft_id: &str,
        cx: &mut Context<Self>,
    ) {
        let now = Instant::now();
        let Some(draft) = self
            .pending_workflow_approvals
            .iter()
            .find(|d| d.draft_id == draft_id)
            .cloned()
        else {
            self.pop_workflow_approval_and_advance(draft_id);
            cx.notify();
            return;
        };
        if !draft.is_cooldown_elapsed(now) {
            self.toast_text = Some((friendly_backend_error("E_APPROVAL_CALMDOWN_ACTIVE"), true));
            cx.notify();
            return;
        }

        if is_ipc_connected() {
            let dirty = self.async_dirty.clone();
            let toasts = self.pending_toasts.clone();
            let ok_msg = i18n::t_or_str(
                "",
                "已确认并放行高危动作流执行",
                "High-risk workflow approved for execution",
            );
            call_rpc(
                "settings",
                "workflow.approveDraft",
                json!({
                    "draftId": draft.draft_id,
                    "workflowId": draft.workflow_id,
                }),
                move |res| {
                    let is_err = res.get("error").is_some()
                        || res.get("ok").and_then(Value::as_bool) == Some(false);
                    if let Ok(mut tg) = toasts.lock() {
                        if is_err {
                            let raw = res
                                .get("error")
                                .and_then(|e| {
                                    e.as_str().or_else(|| e.get("message").and_then(Value::as_str))
                                })
                                .unwrap_or("E_APPROVAL_EXPIRED");
                            tg.push((friendly_backend_error(raw), true));
                        } else {
                            tg.push((ok_msg, false));
                        }
                    }
                    dirty.store(true, Ordering::Release);
                },
            );
        } else {
            self.toast_text = Some((
                i18n::t_or_str(
                    "",
                    "已记录批准（预览态未连接主引擎）",
                    "Approval recorded (standalone preview)",
                ),
                false,
            ));
        }
        self.pop_workflow_approval_and_advance(draft_id);
        cx.notify();
    }

    /// 人类拒绝并拦截高危动作流草稿
    pub(in crate::views) fn reject_workflow_approval_draft(
        &mut self,
        draft_id: &str,
        cx: &mut Context<Self>,
    ) {
        let workflow_id = self
            .pending_workflow_approvals
            .iter()
            .find(|d| d.draft_id == draft_id)
            .map(|d| d.workflow_id.clone())
            .unwrap_or_default();

        if is_ipc_connected() {
            let dirty = self.async_dirty.clone();
            let toasts = self.pending_toasts.clone();
            let reject_msg = i18n::t_or_str(
                "",
                "已拦截并拒绝该高危动作流草稿",
                "High-risk workflow draft rejected",
            );
            call_rpc(
                "settings",
                "workflow.rejectDraft",
                json!({
                    "draftId": draft_id,
                    "workflowId": workflow_id,
                    "reason": "rejected_by_user",
                }),
                move |_res| {
                    if let Ok(mut tg) = toasts.lock() {
                        tg.push((reject_msg, false));
                    }
                    dirty.store(true, Ordering::Release);
                },
            );
        }
        self.pop_workflow_approval_and_advance(draft_id);
        cx.notify();
    }

    /// 当收到 P1 的 `workflow:approvalResolved` 事件时移除已决草稿
    pub(in crate::views) fn remove_workflow_approval_draft(
        &mut self,
        draft_id: &str,
        cx: &mut Context<Self>,
    ) {
        self.pop_workflow_approval_and_advance(draft_id);
        cx.notify();
    }

    pub(super) fn render_workflow_approval_modal(
        &mut self,
        draft_id: String,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let now = Instant::now();
        let draft_opt = self
            .pending_workflow_approvals
            .iter()
            .find(|d| d.draft_id == draft_id)
            .cloned();
        let total_pending = self.pending_workflow_approvals.len();

        let Some(draft) = draft_opt else {
            return v_flex()
                .w_full()
                .p(px(22.0))
                .gap(px(14.0))
                .child(
                    div()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                        .text_color(pal.text_secondary)
                        .child(i18n::t_or(
                            "",
                            "该审批草稿已处理或已过期",
                            "This approval draft has already been resolved or expired.",
                        )),
                )
                .child(
                    h_dir().justify_end().child(
                        std_button(
                            "wf-approval-close-empty",
                            i18n::t_or("common.close", "关闭", "Close"),
                            BTN_H_STANDARD,
                        )
                        .outline()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.active_modal = None;
                            cx.notify();
                        })),
                    ),
                );
        };

        let remain_ms = draft.remaining_cooldown_ms(now);
        let in_cooldown = remain_ms > 0;
        let remain_s = remain_ms.to_string();
        let pending_s = total_pending.to_string();
        let actions_count_s = draft.actions.len().to_string();
        let mono_font = resolved_mono_font_family(cx);
        let draft_id_for_approve = draft.draft_id.clone();
        let draft_id_for_reject = draft.draft_id.clone();

        v_flex()
            .w_full()
            .min_w_0()
            .p(px(22.0))
            .gap(px(14.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .items_center()
                            .gap(px(10.0))
                            .child(
                                div()
                                    .size(px(32.0))
                                    .flex_shrink_0()
                                    .rounded(spx(R_CONTROL))
                                    .bg(hex_alpha(0xEF4444, if pal.dark { 0x2E } else { 0x1F }))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_svg("shield-alert", 16.0).text_color(pal.danger)),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_TITLE,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(i18n::t_or(
                                                "",
                                                "高危动作流安全审批 (L3)",
                                                "High-Risk Workflow Approval (L3)",
                                            )),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .text_color(pal.text_muted)
                                            .child(draft.workflow_name.clone()),
                                    ),
                            ),
                    )
                    .when(total_pending > 1, |row| {
                        row.child(status_pill(
                            pal.warning,
                            fmt_bilingual(
                                "队列 {{count}} 项",
                                "{{count}} pending",
                                &[("count", pending_s.as_str())],
                            ),
                            pal,
                        ))
                    }),
            )
            .child(
                h_dir()
                    .w_full()
                    .flex_wrap()
                    .items_center()
                    .gap(px(8.0))
                    .px(px(10.0))
                    .py(px(8.0))
                    .rounded(spx(R_CONTROL))
                    .bg(pal.control_track)
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::t_or("", "草稿 ID", "Draft ID")),
                    )
                    .child(
                        div()
                            .font_family(mono_font.clone())
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(draft.draft_id.clone()),
                    )
                    .child(status_pill(
                        pal.danger,
                        fmt_bilingual(
                            "{{count}} 个高危动作",
                            "{{count}} action(s)",
                            &[("count", actions_count_s.as_str())],
                        ),
                        pal,
                    )),
            )
            .when(!draft.summary.is_empty(), |box_el| {
                box_el.child(
                    div()
                        .w_full()
                        .min_w_0()
                        .whitespace_normal()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                        .line_height(crate::typography::spx(20.0))
                        .text_color(pal.text_secondary)
                        .child(draft.summary.clone()),
                )
            })
            .child(
                div()
                    .id("wf-approval-actions-scroll")
                    .w_full()
                    .max_h(px(240.0))
                    .overflow_y_scrollbar()
                    .rounded(spx(R_CONTROL))
                    .border_1()
                    .border_color(pal.border_subtle)
                    .bg(pal.surface_bg)
                    .p(px(10.0))
                    .child(
                        v_flex()
                            .w_full()
                            .gap(px(8.0))
                            .when(draft.actions.is_empty(), |list| {
                                list.child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .text_color(pal.text_muted)
                                        .child(i18n::t_or(
                                            "",
                                            "未提供分步动作预览，请谨慎核对动作流名称与草稿 ID 后再决定。",
                                            "No per-step action preview provided. Verify the workflow name and draft ID carefully.",
                                        )),
                                )
                            })
                            .children(draft.actions.iter().enumerate().map(|(idx, act)| {
                                v_flex()
                                    .w_full()
                                    .min_w_0()
                                    .p(px(10.0))
                                    .gap(px(4.0))
                                    .rounded(spx(R_CONTROL))
                                    .bg(pal.control_track)
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .items_center()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .font_family(mono_font.clone())
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.danger)
                                                    .child(format!("#{} {}", idx + 1, act.kind)),
                                            )
                                            .when(!act.reason.is_empty(), |r| {
                                                r.child(
                                                    div()
                                                        .text_size(crate::typography::fpx(
                                                            crate::typography::TYPE_CAPTION,
                                                        ))
                                                        .text_color(pal.warning)
                                                        .child(act.reason.clone()),
                                                )
                                            }),
                                    )
                                    .when(!act.description.is_empty(), |d| {
                                        d.child(
                                            div()
                                                .whitespace_normal()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_BODY,
                                                ))
                                                .text_color(pal.text_primary)
                                                .child(act.description.clone()),
                                        )
                                    })
                                    .when(!act.target.is_empty() || !act.command.is_empty(), |d| {
                                        let detail = if !act.command.is_empty() {
                                            act.command.clone()
                                        } else {
                                            act.target.clone()
                                        };
                                        d.child(
                                            div()
                                                .font_family(mono_font.clone())
                                                .whitespace_normal()
                                                .text_size(crate::typography::fpx(
                                                    crate::typography::TYPE_CAPTION,
                                                ))
                                                .text_color(pal.text_secondary)
                                                .child(detail),
                                        )
                                    })
                            })),
                    ),
            )
            .when(in_cooldown, |box_el| {
                box_el.child(
                    h_dir()
                        .w_full()
                        .items_center()
                        .gap(px(6.0))
                        .px(px(10.0))
                        .py(px(6.0))
                        .rounded(spx(R_CONTROL))
                        .bg(pal.control_track)
                        .child(lucide_svg("clock", 13.0).text_color(pal.warning))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.warning)
                                .child(fmt_bilingual(
                                    "防误触冷静期保护中（剩余 {{ms}} ms），暂不允许确认或按回车放行",
                                    "Anti-misclick cooldown active ({{ms}} ms remaining); confirmation is locked.",
                                    &[("ms", remain_s.as_str())],
                                )),
                        ),
                )
            })
            .child(
                h_dir()
                    .w_full()
                    .pt(px(4.0))
                    .justify_end()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        std_button(
                            "wf-approval-reject",
                            i18n::t_or("", "拒绝并拦截", "Reject"),
                            BTN_H_STANDARD,
                        )
                        .outline()
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.reject_workflow_approval_draft(&draft_id_for_reject, cx);
                        })),
                    )
                    .child(
                        std_button(
                            "wf-approval-approve",
                            i18n::t_or("", "确认并放行执行", "Approve & Execute"),
                            BTN_H_STANDARD,
                        )
                        .danger()
                        .disabled(in_cooldown)
                        .on_click(cx.listener(move |this, _, _, cx| {
                            this.approve_workflow_approval_draft(&draft_id_for_approve, cx);
                        })),
                    ),
            )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn l3_approval_500ms_cooldown_blocks_early_confirm_and_unlocks_at_500ms() {
        let t0 = Instant::now();
        let payload = json!({
            "draftId": "draft-001",
            "workflowId": "wf-clean",
            "workflowName": "Clean Build Artifacts",
            "summary": "Will run shell script",
            "actions": [
                {
                    "kind": "RunProgram",
                    "description": "Execute cleanup script",
                    "command": "pwsh -NoProfile cleanup.ps1",
                    "reason": "Elevated shell execution"
                }
            ]
        });
        let draft = parse_pending_workflow_approval(&payload, t0).expect("valid L3 draft");
        assert!(!draft.is_cooldown_elapsed(t0));
        assert_eq!(draft.remaining_cooldown_ms(t0), 500);
        let t_300 = t0 + Duration::from_millis(300);
        assert!(!draft.is_cooldown_elapsed(t_300));
        assert_eq!(draft.remaining_cooldown_ms(t_300), 200);
        let t_500 = t0 + Duration::from_millis(500);
        assert!(draft.is_cooldown_elapsed(t_500));
        assert_eq!(draft.remaining_cooldown_ms(t_500), 0);
    }

    #[test]
    fn l3_approval_queue_enforces_max_5_drafts_and_dedups_same_draft_id() {
        let t0 = Instant::now();
        let mut queue = Vec::new();
        for i in 0..MAX_PENDING_L3_DRAFTS {
            let p = json!({ "draftId": format!("d-{i}"), "workflowName": "W" });
            let d = parse_pending_workflow_approval(&p, t0).unwrap();
            assert!(enqueue_pending_workflow_approval(&mut queue, d));
        }
        assert_eq!(queue.len(), MAX_PENDING_L3_DRAFTS);

        // 同 draftId 更新覆盖应成功且不膨胀队列
        let dup = parse_pending_workflow_approval(
            &json!({ "draftId": "d-2", "workflowName": "Updated" }),
            t0 + Duration::from_millis(10),
        )
        .unwrap();
        assert!(enqueue_pending_workflow_approval(&mut queue, dup));
        assert_eq!(queue.len(), MAX_PENDING_L3_DRAFTS);
        assert_eq!(queue[2].workflow_name, "Updated");

        // 第 6 条不同 draftId 应被拒（对齐 E_APPROVAL_QUEUE_FULL）
        let overflow = parse_pending_workflow_approval(&json!({ "draftId": "d-overflow" }), t0).unwrap();
        assert!(!enqueue_pending_workflow_approval(&mut queue, overflow));
    }
}
