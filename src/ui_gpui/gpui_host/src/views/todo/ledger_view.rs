// ─────────────────────────────────────────────────────────────────────────────
// todo/ledger_view.rs — 人机协同任务/步骤状态与来龙去脉/异常记账本 UI
// ─────────────────────────────────────────────────────────────────────────────

use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::input::{InputEvent, InputState};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AppContext as _, Context, Entity, Focusable as _, FontWeight, InteractiveElement as _,
    IntoElement, ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
    Subscription, Window,
};
use serde_json::json;
use tools3000_ipc_client::call_rpc;
use tools3000_todo_engine::{
    now_unix_ms, step_ledger_entries, unresolved_alert_entries, unresolved_error_count,
    unresolved_pending_count, LedgerKind, LedgerReportParams, StepStatus, TaskLedgerEntry,
    TodoStep, TodoTask, WorkState,
};

use crate::assets_icons::lucide_svg;
use crate::host_router::is_ipc_connected;
use crate::i18n::{self, h_dir, ltr_isolate, RtlStyledExt};
use crate::theme_bridge::{hex_alpha, GpuiPalette};
use crate::ui_primitives::{
    flat_divider, fpx, spx, t3k_button, t3k_input, BTN_H_COMPACT, R_CARD, R_CONTROL, TYPE_CAPTION,
};

use super::detail_pane::format_task_timestamp_zh;
use super::{AsyncTodoOutcome, TodoAppView};

/// 来龙去脉时间线筛选标签
#[derive(Debug, Clone, Copy, PartialEq, Eq, Default)]
pub enum LedgerFilterTab {
    #[default]
    All,
    Alerts,
    Progress,
}

/// 记账本交互态（打包收纳于 TodoAppView.ledger_state）
pub struct TodoLedgerUiState {
    pub filter: LedgerFilterTab,
    pub compose_kind: LedgerKind,
    pub compose_step_id: Option<String>,
    pub expanded_step_id: Option<String>,
    pub resolving_entry_id: Option<String>,
    pub compose_input: Entity<InputState>,
    pub resolve_input: Entity<InputState>,
}

impl TodoLedgerUiState {
    pub fn new(window: &mut Window, cx: &mut Context<TodoAppView>) -> Self {
        let compose_input = cx.new(|cx| {
            InputState::new(window, cx)
                .placeholder(i18n::tr_zh("记一笔进度、异常或拍板结论..."))
        });
        let resolve_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh("输入拍板结论（可选），回车确认解决"))
        });
        Self {
            filter: LedgerFilterTab::All,
            compose_kind: LedgerKind::Progress,
            compose_step_id: None,
            expanded_step_id: None,
            resolving_entry_id: None,
            compose_input,
            resolve_input,
        }
    }

    pub fn is_focused(&self, window: &Window, cx: &Context<TodoAppView>) -> bool {
        self.compose_input.focus_handle(cx).is_focused(window)
            || self.resolve_input.focus_handle(cx).is_focused(window)
    }

    pub fn is_composing(&self, cx: &gpui_kit::App) -> bool {
        self.compose_input.read(cx).is_composing() || self.resolve_input.read(cx).is_composing()
    }

    pub fn attach_subscriptions(
        &self,
        window: &mut Window,
        cx: &mut Context<TodoAppView>,
        subs: &mut Vec<Subscription>,
    ) {
        subs.push(cx.subscribe_in(
            &self.compose_input,
            window,
            |this, _state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    if let Some(tid) = this.selected_task_id.clone() {
                        this.submit_manual_ledger_entry(&tid, window, cx);
                    }
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &self.resolve_input,
            window,
            |this, _state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    if let (Some(tid), Some(eid)) = (
                        this.selected_task_id.clone(),
                        this.ledger_state.resolving_entry_id.clone(),
                    ) {
                        let note = this.ledger_state.resolve_input.read(cx).value().to_string();
                        this.resolve_alert_with_note(&tid, &eid, Some(note), window, cx);
                    }
                }
            },
        ));
    }

    pub fn refresh_placeholders(&self, window: &mut Window, cx: &mut Context<TodoAppView>) {
        self.compose_input.update(cx, |s, cx| {
            s.set_placeholder(
                i18n::tr_zh("记一笔进度、异常或拍板结论..."),
                window,
                cx,
            );
        });
        self.resolve_input.update(cx, |s, cx| {
            s.set_placeholder(
                i18n::tr_zh("输入拍板结论（可选），回车确认解决"),
                window,
                cx,
            );
        });
    }
}

/// 返回任务级 WorkState 的视觉样式元信息 `(icon, label, accent_hex)`（Todo/Done 不打扰列表）
pub fn work_state_visual(task: &TodoTask) -> Option<(&'static str, SharedString, u32)> {
    if task.completed {
        return None;
    }
    let errs = unresolved_error_count(task);
    let pends = unresolved_pending_count(task);
    match task.work_state {
        WorkState::Blocked => {
            let lbl = if errs > 0 {
                i18n::tr_zh_fmt("有异常 {{count}}", &[("count", &errs.to_string())])
            } else {
                i18n::tr_zh("有异常")
            };
            Some(("circle-alert", lbl, 0xE11D48))
        }
        WorkState::PendingDecision => {
            let lbl = if pends > 0 {
                i18n::tr_zh_fmt("待拍板 {{count}}", &[("count", &pends.to_string())])
            } else {
                i18n::tr_zh("待拍板")
            };
            Some(("clock", lbl, 0xD97706))
        }
        WorkState::ReadyForReview => Some(("eye", i18n::tr_zh("待验收"), 0x2563EB)),
        WorkState::InProgress => Some(("activity", i18n::tr_zh("进行中"), 0x0D9488)),
        WorkState::Todo | WorkState::Done => None,
    }
}

/// 渲染任务列表行克制工作态微徽章（0 Emoji 全 Lucide SVG）
pub fn render_work_state_badge(task: &TodoTask, pal: GpuiPalette) -> Option<impl IntoElement> {
    let (icon, label, rgb_hex) = work_state_visual(task)?;
    let fg = match task.work_state {
        WorkState::Blocked => pal.danger,
        WorkState::PendingDecision => pal.warning,
        WorkState::ReadyForReview => pal.accent_text,
        WorkState::InProgress => pal.success,
        _ => pal.text_secondary,
    };
    Some(
        h_dir()
            .px(px(5.5))
            .py(px(1.0))
            .rounded(px(4.0))
            .bg(hex_alpha(rgb_hex, if pal.dark { 0x2A } else { 0x14 }))
            .gap(px(3.5))
            .items_center()
            .child(lucide_svg(icon, 10.5).flex_shrink_0().text_color(fg))
            .child(
                div()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(fg)
                    .whitespace_nowrap()
                    .child(label),
            ),
    )
}

fn ledger_kind_meta(kind: LedgerKind, pal: GpuiPalette) -> (&'static str, SharedString, gpui_kit::Hsla, u32) {
    match kind {
        LedgerKind::Progress => ("activity", i18n::tr_zh("进度"), pal.success, 0x16A34A),
        LedgerKind::Error => ("circle-alert", i18n::tr_zh("异常"), pal.danger, 0xE11D48),
        LedgerKind::Pending => ("clock", i18n::tr_zh("待定"), pal.warning, 0xD97706),
        LedgerKind::Decision => ("check", i18n::tr_zh("拍板"), pal.accent_text, 0x2563EB),
        LedgerKind::Review => ("eye", i18n::tr_zh("待验收"), pal.accent_text, 0x7C3AED),
        LedgerKind::Note => ("file-text", i18n::tr_zh("记录"), pal.text_secondary, 0x64748B),
    }
}

fn step_status_meta(status: StepStatus, pal: GpuiPalette) -> Option<(&'static str, SharedString, gpui_kit::Hsla, u32)> {
    match status {
        StepStatus::Blocked => Some(("circle-alert", i18n::tr_zh("异常"), pal.danger, 0xE11D48)),
        StepStatus::PendingDecision => Some(("clock", i18n::tr_zh("待定"), pal.warning, 0xD97706)),
        StepStatus::InProgress => Some(("activity", i18n::tr_zh("进行中"), pal.success, 0x0D9488)),
        StepStatus::Skipped => Some(("ban", i18n::tr_zh("跳过"), pal.text_muted, 0x64748B)),
        StepStatus::Todo | StepStatus::Done => None,
    }
}

/// 纯函数：按时间线筛选标签过滤记账条目（倒序展示，最新置顶）
pub fn filter_ledger_entries(task: &TodoTask, filter: LedgerFilterTab) -> Vec<&TaskLedgerEntry> {
    let mut list: Vec<&TaskLedgerEntry> = task
        .ledger
        .iter()
        .filter(|e| match filter {
            LedgerFilterTab::All => true,
            LedgerFilterTab::Alerts => matches!(e.kind, LedgerKind::Error | LedgerKind::Pending),
            LedgerFilterTab::Progress => matches!(
                e.kind,
                LedgerKind::Progress | LedgerKind::Decision | LedgerKind::Review | LedgerKind::Note
            ),
        })
        .collect();
    list.reverse();
    list
}

impl TodoAppView {
    pub(super) fn submit_manual_ledger_entry(
        &mut self,
        task_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let summary = self
            .ledger_state
            .compose_input
            .read(cx)
            .value()
            .trim()
            .to_string();
        if summary.is_empty() {
            return;
        }
        let params = LedgerReportParams {
            step_id: self.ledger_state.compose_step_id.clone(),
            kind: self.ledger_state.compose_kind,
            actor: i18n::tr_zh_str("我"),
            summary,
            detail: String::new(),
            artifacts: Vec::new(),
            mark_step_done: false,
            resolve_entry_id: None,
            now_ms: now_unix_ms(),
        };
        match self.store.add_ledger_entry(task_id, params) {
            Ok(_) => {
                self.ledger_state
                    .compose_input
                    .update(cx, |s, cx| s.set_value("", window, cx));
                self.status_notice = Some(i18n::tr_zh_str("已写入来龙去脉记账本"));
                self.reconcile_selected_task_context(Some(window), cx);
            }
            Err(e) => self.report_store_error(&e),
        }
        cx.notify();
    }

    pub(super) fn resolve_alert_with_note(
        &mut self,
        task_id: &str,
        entry_id: &str,
        decision_note: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let actor = i18n::tr_zh_str("我");
        let clean_note = decision_note
            .map(|s| s.trim().to_string())
            .filter(|s| !s.is_empty());
        let res = self.store.resolve_ledger_entry(
            task_id,
            entry_id,
            &actor,
            clean_note.as_deref(),
        );
        match res {
            Ok(_) => {
                self.ledger_state.resolving_entry_id = None;
                self.ledger_state
                    .resolve_input
                    .update(cx, |s, cx| s.set_value("", window, cx));
                self.status_notice = Some(i18n::tr_zh_str("已标记解决并自动更新任务状态"));
                self.reconcile_selected_task_context(Some(window), cx);
            }
            Err(e) => self.report_store_error(&e),
        }
        cx.notify();
    }

    pub(super) fn open_ledger_artifact_path(&self, raw_path: &str, cx: &mut Context<Self>) {
        let p = raw_path.trim().to_string();
        if p.is_empty() || !is_ipc_connected() {
            return;
        }
        let queue = self.async_outcomes.clone();
        call_rpc("todo", "todo.openAttachment", json!({ "path": p }), move |val| {
            if !val
                .get("success")
                .and_then(serde_json::Value::as_bool)
                .unwrap_or(false)
            {
                Self::push_async_outcome(
                    &queue,
                    AsyncTodoOutcome::ToastError(i18n::tr_zh_str("无法打开产出物路径")),
                );
            }
        });
        self.spawn_async_outcome_poller(cx, 120);
    }

    /// 1. 详情页顶部「未解决异常与待定」置顶告警卡（仅存在未解决 Error/Pending 时出现，0 噪音）
    pub(super) fn render_detail_unresolved_alerts(
        &self,
        task: &TodoTask,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        let alerts = unresolved_alert_entries(task);
        if alerts.is_empty() {
            return None;
        }
        let cnt_str = alerts.len().to_string();
        let tid_base = task.id.clone();

        Some(
            v_flex()
                .w_full()
                .flex_shrink_0()
                .p(px(10.0))
                .rounded(px(R_CARD))
                .bg(hex_alpha(0xE11D48, if pal.dark { 0x1E } else { 0x0C }))
                .border_1()
                .border_color(hex_alpha(0xE11D48, if pal.dark { 0x48 } else { 0x2E }))
                .gap(px(8.0))
                .child(
                    h_dir()
                        .w_full()
                        .items_center()
                        .justify_between()
                        .child(
                            h_dir()
                                .gap(px(6.0))
                                .items_center()
                                .child(
                                    lucide_svg("circle-alert", 14.0)
                                        .flex_shrink_0()
                                        .text_color(pal.danger),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.danger)
                                        .child(i18n::tr_zh_fmt(
                                            "未解决异常与待定 ({{count}})",
                                            &[("count", &cnt_str)],
                                        )),
                                ),
                        ),
                )
                .children(alerts.into_iter().map(|entry| {
                    let (_, kind_lbl, kind_fg, kind_rgb) = ledger_kind_meta(entry.kind, pal);
                    let tid_quick = tid_base.clone();
                    let eid_quick = entry.id.clone();
                    let eid_open_resolve = entry.id.clone();
                    let tid_submit = tid_base.clone();
                    let eid_submit = entry.id.clone();
                    let is_resolving =
                        self.ledger_state.resolving_entry_id.as_deref() == Some(entry.id.as_str());
                    let step_snap = entry.step_title_snapshot.clone();
                    let actor = entry.actor.clone();
                    let detail = entry.detail.clone();
                    let artifacts = entry.artifacts.clone();

                    v_flex()
                        .w_full()
                        .p(px(8.5))
                        .rounded(px(R_CONTROL))
                        .bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.border_hairline)
                        .gap(px(5.0))
                        .child(
                            h_dir()
                                .w_full()
                                .gap(px(5.0))
                                .flex_wrap()
                                .items_center()
                                .child(
                                    div()
                                        .px(px(5.5))
                                        .py(px(1.0))
                                        .rounded(px(4.0))
                                        .bg(hex_alpha(kind_rgb, if pal.dark { 0x2B } else { 0x16 }))
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(kind_fg)
                                        .child(kind_lbl),
                                )
                                .when(!actor.trim().is_empty(), |r| {
                                    r.child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(format!("@{actor}")),
                                    )
                                })
                                .when(!step_snap.trim().is_empty(), |r| {
                                    r.child(
                                        div()
                                            .px(px(5.5))
                                            .py(px(1.0))
                                            .rounded(px(4.0))
                                            .bg(pal.surface_elevated)
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_fmt(
                                                "步骤：{{step}}",
                                                &[("step", step_snap.as_str())],
                                            )),
                                    )
                                }),
                        )
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_primary)
                                .text_start_dir()
                                .child(entry.summary.clone()),
                        )
                        .when(!detail.trim().is_empty(), |c| {
                            c.child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .text_start_dir()
                                    .child(detail),
                            )
                        })
                        .when(!artifacts.is_empty(), |c| {
                            c.child(
                                h_dir().flex_wrap().gap(px(4.0)).children(
                                    artifacts.into_iter().enumerate().map(|(aidx, art)| {
                                        let open_p = art.clone();
                                        h_dir()
                                            .id(SharedString::from(format!(
                                                "alert-art-{}-{aidx}",
                                                entry.id
                                            )))
                                            .px(px(6.0))
                                            .py(px(2.0))
                                            .rounded(px(4.0))
                                            .bg(pal.surface_elevated)
                                            .gap(px(4.0))
                                            .items_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_ledger_artifact_path(&open_p, cx);
                                            }))
                                            .child(
                                                lucide_svg("folder-open", 11.0)
                                                    .text_color(pal.accent_text),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.accent_text)
                                                    .child(ltr_isolate(&art)),
                                            )
                                    }),
                                ),
                            )
                        })
                        .child(
                            h_dir()
                                .pt(px(2.0))
                                .gap(px(6.0))
                                .items_center()
                                .child(
                                    t3k_button(
                                        SharedString::from(format!("resolve-quick-{}", entry.id)),
                                        i18n::tr_zh("标记已解决"),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .px(spx(8.0))
                                    .text_size(fpx(TYPE_CAPTION))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.resolve_alert_with_note(
                                            &tid_quick, &eid_quick, None, window, cx,
                                        );
                                    })),
                                )
                                .child(
                                    t3k_button(
                                        SharedString::from(format!("resolve-decide-{}", entry.id)),
                                        i18n::tr_zh("写拍板结论"),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .px(spx(8.0))
                                    .text_size(fpx(TYPE_CAPTION))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.ledger_state.resolving_entry_id =
                                            Some(eid_open_resolve.clone());
                                        this.ledger_state
                                            .resolve_input
                                            .update(cx, |s, cx| s.focus(window, cx));
                                        cx.notify();
                                    })),
                                ),
                        )
                        .when(is_resolving, |c| {
                            c.child(
                                h_dir()
                                    .gap(px(6.0))
                                    .items_center()
                                    .child(
                                        div().flex_1().min_w_0().child(
                                            t3k_input(
                                                &self.ledger_state.resolve_input,
                                                BTN_H_COMPACT,
                                            ),
                                        ),
                                    )
                                    .child(
                                        t3k_button(
                                            SharedString::from(format!(
                                                "resolve-confirm-{}",
                                                entry.id
                                            )),
                                            i18n::tr_zh("确认"),
                                            BTN_H_COMPACT,
                                        )
                                        .primary()
                                        .px(spx(10.0))
                                        .text_size(fpx(TYPE_CAPTION))
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            let note = this
                                                .ledger_state
                                                .resolve_input
                                                .read(cx)
                                                .value()
                                                .to_string();
                                            this.resolve_alert_with_note(
                                                &tid_submit,
                                                &eid_submit,
                                                Some(note),
                                                window,
                                                cx,
                                            );
                                        })),
                                    ),
                            )
                        })
                })),
        )
    }

    /// 2. 详情页子步骤行内右侧状态胶囊 & 点击展开该步骤专属子时间线
    pub(super) fn render_step_status_pill(
        &self,
        task: &TodoTask,
        step: &TodoStep,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let step_entries = step_ledger_entries(task, &step.id);
        let cnt = step_entries.len();
        let sid_toggle = step.id.clone();
        let meta = step_status_meta(step.status, pal);

        let show_pill = meta.is_some() || cnt > 0;
        h_dir()
            .flex_shrink_0()
            .gap(px(4.0))
            .items_center()
            .when(show_pill, |r| {
                let (icon, lbl, fg, rgb_hex) = meta.unwrap_or_else(|| {
                    (
                        "history",
                        SharedString::from(cnt.to_string()),
                        pal.text_muted,
                        0x64748B,
                    )
                });
                let tip = if step.status_summary.trim().is_empty() {
                    i18n::tr_zh("查看或记录该步骤的来龙去脉")
                } else {
                    SharedString::from(step.status_summary.clone())
                };
                r.child(
                    h_dir()
                        .id(SharedString::from(format!("step-led-pill-{}", step.id)))
                        .px(px(5.5))
                        .py(px(1.5))
                        .rounded(px(99.0))
                        .bg(hex_alpha(rgb_hex, if pal.dark { 0x28 } else { 0x14 }))
                        .gap(px(3.0))
                        .items_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(hex_alpha(rgb_hex, if pal.dark { 0x3A } else { 0x22 })))
                        .tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            if this.ledger_state.expanded_step_id.as_deref()
                                == Some(sid_toggle.as_str())
                            {
                                this.ledger_state.expanded_step_id = None;
                            } else {
                                this.ledger_state.expanded_step_id = Some(sid_toggle.clone());
                                this.ledger_state.compose_step_id = Some(sid_toggle.clone());
                            }
                            cx.notify();
                        }))
                        .child(lucide_svg(icon, 10.0).flex_shrink_0().text_color(fg))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(fg)
                                .whitespace_nowrap()
                                .child(lbl),
                        ),
                )
            })
    }

    /// 展开渲染某子步骤专属记账子记录（折叠态返回 None）
    pub(super) fn render_step_expanded_ledger(
        &self,
        task: &TodoTask,
        step: &TodoStep,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<impl IntoElement> {
        if self.ledger_state.expanded_step_id.as_deref() != Some(step.id.as_str()) {
            return None;
        }
        let entries = step_ledger_entries(task, &step.id);
        let sid_bind = step.id.clone();

        Some(
            v_flex()
                .w_full()
                .ml(px(22.0))
                .mb(px(4.0))
                .p(px(7.0))
                .rounded(px(R_CONTROL))
                .bg(pal.surface_elevated)
                .border_1()
                .border_color(pal.border_hairline)
                .gap(px(4.0))
                .when(entries.is_empty(), |col| {
                    col.child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh("该步骤暂无汇报记录")),
                    )
                })
                .children(entries.into_iter().rev().take(6).map(|e| {
                    let (_, kind_lbl, fg, _) = ledger_kind_meta(e.kind, pal);
                    let actor = if e.actor.trim().is_empty() {
                        String::new()
                    } else {
                        format!("@{} ", e.actor)
                    };
                    h_dir()
                        .gap(px(5.0))
                        .items_start()
                        .child(
                            div()
                                .flex_shrink_0()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(fg)
                                .child(format!("[{kind_lbl}]")),
                        )
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_primary)
                                .text_start_dir()
                                .child(format!("{actor}{}", e.summary)),
                        )
                }))
                .child(
                    h_dir().pt(px(2.0)).child(
                        div()
                            .id(SharedString::from(format!("step-bind-log-{}", step.id)))
                            .px(px(6.0))
                            .py(px(2.0))
                            .rounded(px(4.0))
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.accent_text)
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.ledger_state.compose_step_id = Some(sid_bind.clone());
                                this.ledger_state
                                    .compose_input
                                    .update(cx, |s, cx| s.focus(window, cx));
                                cx.notify();
                            }))
                            .child(i18n::tr_zh("+ 为此步骤记一笔")),
                    ),
                ),
        )
    }

    /// 3. 详情页底部完整「来龙去脉与记账本」卡片
    pub(super) fn render_detail_ledger_card(
        &self,
        task: &TodoTask,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let total_entries = task.ledger.len();
        let visible_entries = filter_ledger_entries(task, self.ledger_state.filter);
        let tid_submit = task.id.clone();
        let active_step_name = self
            .ledger_state
            .compose_step_id
            .as_deref()
            .and_then(|sid| task.steps.iter().find(|s| s.id == sid))
            .map(|s| s.title.clone());

        let filter_tabs: [(LedgerFilterTab, SharedString); 3] = [
            (LedgerFilterTab::All, i18n::tr_zh("全部")),
            (LedgerFilterTab::Alerts, i18n::tr_zh("异常与待定")),
            (LedgerFilterTab::Progress, i18n::tr_zh("进度与决策")),
        ];
        let compose_kinds: [LedgerKind; 5] = [
            LedgerKind::Progress,
            LedgerKind::Error,
            LedgerKind::Pending,
            LedgerKind::Decision,
            LedgerKind::Note,
        ];

        v_flex()
            .w_full()
            .flex_shrink_0()
            .p(px(11.0))
            .rounded(px(R_CARD))
            .bg(pal.surface_bg)
            .border_1()
            .border_color(pal.border_subtle)
            .gap(px(8.0))
            // 卡片标题行
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                lucide_svg("history", 13.5)
                                    .flex_shrink_0()
                                    .text_color(pal.text_muted),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh("来龙去脉与记账本")),
                            ),
                    )
                    .child(
                        div()
                            .px(px(6.0))
                            .py(px(1.0))
                            .rounded(px(99.0))
                            .bg(pal.surface_elevated)
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(total_entries.to_string()),
                    ),
            )
            // 筛选胶囊条
            .when(total_entries > 0, |col| {
                col.child(
                    h_dir().gap(px(5.0)).flex_wrap().children(filter_tabs.into_iter().map(
                        |(tab, lbl)| {
                            let active = self.ledger_state.filter == tab;
                            div()
                                .id(SharedString::from(format!("led-tab-{tab:?}")))
                                .px(px(7.0))
                                .py(px(2.5))
                                .rounded(px(99.0))
                                .cursor_pointer()
                                .bg(if active {
                                    pal.accent
                                } else {
                                    pal.surface_elevated
                                })
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(if active {
                                    pal.on_accent
                                } else {
                                    pal.text_secondary
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.ledger_state.filter = tab;
                                    cx.notify();
                                }))
                                .child(lbl)
                        },
                    )),
                )
            })
            // 快速人工记账区
            .child(
                v_flex()
                    .w_full()
                    .gap(px(5.0))
                    .child(
                        h_dir().gap(px(4.0)).flex_wrap().items_center().children(
                            compose_kinds.into_iter().map(|kind| {
                                let (_, lbl, fg, rgb_hex) = ledger_kind_meta(kind, pal);
                                let selected = self.ledger_state.compose_kind == kind;
                                div()
                                    .id(SharedString::from(format!(
                                        "led-compose-kind-{}",
                                        kind.as_str()
                                    )))
                                    .px(px(6.0))
                                    .py(px(2.0))
                                    .rounded(px(4.0))
                                    .cursor_pointer()
                                    .bg(if selected {
                                        hex_alpha(rgb_hex, if pal.dark { 0x38 } else { 0x20 })
                                    } else {
                                        pal.surface_elevated
                                    })
                                    .border_1()
                                    .border_color(if selected {
                                        fg
                                    } else {
                                        pal.border_hairline
                                    })
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if selected { fg } else { pal.text_secondary })
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.ledger_state.compose_kind = kind;
                                        cx.notify();
                                    }))
                                    .child(lbl)
                            }),
                        ),
                    )
                    .when_some(active_step_name, |col, sname| {
                        col.child(
                            h_dir()
                                .gap(px(5.0))
                                .items_center()
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.accent_text)
                                        .child(i18n::tr_zh_fmt(
                                            "关联步骤：{{step}}",
                                            &[("step", sname.as_str())],
                                        )),
                                )
                                .child(
                                    div()
                                        .id("led-clear-step-bind")
                                        .px(px(4.0))
                                        .rounded(px(4.0))
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ledger_state.compose_step_id = None;
                                            cx.notify();
                                        }))
                                        .child(lucide_svg("x", 11.0).text_color(pal.text_muted)),
                                ),
                        )
                    })
                    .child(
                        h_dir()
                            .w_full()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                div().flex_1().min_w_0().child(t3k_input(
                                    &self.ledger_state.compose_input,
                                    BTN_H_COMPACT,
                                )),
                            )
                            .child(
                                t3k_button("led-compose-submit", i18n::tr_zh("记录"), BTN_H_COMPACT)
                                    .outline()
                                    .px(spx(10.0))
                                    .text_size(fpx(TYPE_CAPTION))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.submit_manual_ledger_entry(&tid_submit, window, cx);
                                    })),
                            ),
                    ),
            )
            // 时间线主体
            .when(!visible_entries.is_empty(), |col| {
                col.child(flat_divider(pal)).child(
                    v_flex()
                        .w_full()
                        .gap(px(7.0))
                        .children(visible_entries.into_iter().take(24).map(|entry| {
                            let (icon, kind_lbl, fg, rgb_hex) = ledger_kind_meta(entry.kind, pal);
                            let time_lbl =
                                format_task_timestamp_zh(entry.created_at).unwrap_or_default();
                            let actor = entry.actor.clone();
                            let step_snap = entry.step_title_snapshot.clone();
                            let detail = entry.detail.clone();
                            let resolved = entry.resolved;
                            let artifacts = entry.artifacts.clone();

                            v_flex()
                                .w_full()
                                .p(px(7.5))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .gap(px(3.5))
                                .child(
                                    h_dir()
                                        .w_full()
                                        .items_center()
                                        .justify_between()
                                        .gap(px(5.0))
                                        .child(
                                            h_dir()
                                                .gap(px(5.0))
                                                .items_center()
                                                .flex_wrap()
                                                .child(
                                                    h_dir()
                                                        .px(px(5.0))
                                                        .py(px(1.0))
                                                        .rounded(px(4.0))
                                                        .bg(hex_alpha(
                                                            rgb_hex,
                                                            if pal.dark { 0x26 } else { 0x14 },
                                                        ))
                                                        .gap(px(3.0))
                                                        .items_center()
                                                        .child(
                                                            lucide_svg(icon, 10.0).text_color(fg),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(
                                                                    crate::typography::TYPE_CAPTION,
                                                                ))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(fg)
                                                                .child(kind_lbl),
                                                        ),
                                                )
                                                .when(resolved, |r| {
                                                    r.child(
                                                        div()
                                                            .px(px(5.0))
                                                            .py(px(1.0))
                                                            .rounded(px(4.0))
                                                            .bg(hex_alpha(
                                                                0x16A34A,
                                                                if pal.dark { 0x24 } else { 0x12 },
                                                            ))
                                                            .text_size(crate::typography::fpx(
                                                                crate::typography::TYPE_CAPTION,
                                                            ))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.success)
                                                            .child(i18n::tr_zh("已解决")),
                                                    )
                                                })
                                                .when(!actor.trim().is_empty(), |r| {
                                                    r.child(
                                                        div()
                                                            .text_size(crate::typography::fpx(
                                                                crate::typography::TYPE_CAPTION,
                                                            ))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_secondary)
                                                            .child(format!("@{actor}")),
                                                    )
                                                }),
                                        )
                                        .when(!time_lbl.is_empty(), |r| {
                                            r.child(
                                                div()
                                                    .flex_shrink_0()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(time_lbl),
                                            )
                                        }),
                                )
                                .when(!step_snap.trim().is_empty(), |c| {
                                    c.child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .text_start_dir()
                                            .child(i18n::tr_zh_fmt(
                                                "步骤：{{step}}",
                                                &[("step", step_snap.as_str())],
                                            )),
                                    )
                                })
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_BODY,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .text_start_dir()
                                        .child(entry.summary.clone()),
                                )
                                .when(!detail.trim().is_empty(), |c| {
                                    c.child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .text_start_dir()
                                            .child(detail),
                                    )
                                })
                                .when(!artifacts.is_empty(), |c| {
                                    c.child(h_dir().flex_wrap().gap(px(4.0)).children(
                                        artifacts.into_iter().enumerate().map(|(aidx, art)| {
                                            let open_p = art.clone();
                                            h_dir()
                                                .id(SharedString::from(format!(
                                                    "led-art-{}-{aidx}",
                                                    entry.id
                                                )))
                                                .px(px(5.5))
                                                .py(px(1.5))
                                                .rounded(px(4.0))
                                                .bg(pal.surface_bg)
                                                .border_1()
                                                .border_color(pal.border_hairline)
                                                .gap(px(3.5))
                                                .items_center()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(pal.wash_strong))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.open_ledger_artifact_path(&open_p, cx);
                                                }))
                                                .child(
                                                    lucide_svg("folder-open", 10.5)
                                                        .text_color(pal.accent_text),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(
                                                            crate::typography::TYPE_CAPTION,
                                                        ))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.accent_text)
                                                        .child(ltr_isolate(&art)),
                                                )
                                        }),
                                    ))
                                })
                        })),
                )
            })
            .when(total_entries == 0, |col| {
                col.child(
                    div()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .text_start_dir()
                        .child(i18n::tr_zh(
                            "支持手工记账，也可由外部 AI Agent 通过 t3k todo report 自动回写进度、异常与产出物",
                        )),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tools3000_todo_engine::{RecurrenceRule, LIST_TASKS};

    #[test]
    fn work_state_visual_and_filter_behave_accurately() {
        let task = TodoTask {
            id: "t1".into(),
            list_id: LIST_TASKS.into(),
            title: "部署发布".into(),
            note: String::new(),
            completed: false,
            important: false,
            in_my_day: false,
            my_day_date: String::new(),
            due_date: String::new(),
            reminder_at: String::new(),
            reminder_dismissed_at: String::new(),
            recurrence: RecurrenceRule::None,
            recurrence_interval: 1,
            recurrence_weekdays: Vec::new(),
            assignee: String::new(),
            steps: Vec::new(),
            tags: Vec::new(),
            attached_path: String::new(),
            source_app: String::new(),
            created_at: 1,
            updated_at: 2,
            completed_at: None,
            position: String::new(),
            attachments: Vec::new(),
            work_state: WorkState::Blocked,
            ledger: vec![
                TaskLedgerEntry {
                    id: "l1".into(),
                    kind: LedgerKind::Progress,
                    actor: "claude".into(),
                    summary: "构建通过".into(),
                    created_at: 10,
                    ..Default::default()
                },
                TaskLedgerEntry {
                    id: "l2".into(),
                    kind: LedgerKind::Error,
                    actor: "claude".into(),
                    summary: "证书过期".into(),
                    created_at: 20,
                    ..Default::default()
                },
            ],
            last_report_summary: "证书过期".into(),
            last_report_actor: "claude".into(),
            last_report_at: 20,
        };

        let vis = work_state_visual(&task).expect("blocked badge");
        assert_eq!(vis.0, "circle-alert");
        assert_eq!(filter_ledger_entries(&task, LedgerFilterTab::All).len(), 2);
        assert_eq!(filter_ledger_entries(&task, LedgerFilterTab::Alerts).len(), 1);
        assert_eq!(filter_ledger_entries(&task, LedgerFilterTab::Progress).len(), 1);
    }
}
