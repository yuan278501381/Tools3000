// ─────────────────────────────────────────────────────────────────────────────
// todo/ai_panel.rs — 待办双引擎 UI：0ms 离线 NLP 实时胶囊 + #AI 大模型批量解析 & 详情 AI 拆解步骤
// ─────────────────────────────────────────────────────────────────────────────

use chrono::{Datelike, Local};
use gpui_kit::component::button::ButtonVariants as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, Context, FontWeight, InteractiveElement as _, IntoElement, ParentElement as _,
    SharedString, StatefulInteractiveElement as _, Styled as _,
};
use serde_json::{json, Value};
use tools3000_ipc_client::call_rpc;
use tools3000_todo_engine::{
    parse_natural_todo_now, today_iso_date, NlpChipKind, NlpParseResult, QuickAddParams,
    RecurrenceRule, TodoList, TodoTask, LIST_ALL, LIST_ASSIGNED, LIST_ATTENTION, LIST_COMPLETED,
    LIST_IMPORTANT, LIST_MY_DAY, LIST_PLANNED, LIST_TASKS,
};

use crate::assets_icons::lucide_svg;
use crate::host_router::{is_ipc_connected, push_host_command, HostUiCommand};
use crate::i18n::{self, h_dir, RtlStyledExt};
use crate::theme_bridge::{hex_alpha, GpuiPalette};
use crate::ui_primitives::{
    elevated_card, flat_divider, fpx, spx, t3k_button, BTN_H_COMPACT, R_CARD, R_CONTROL,
    TYPE_CAPTION,
};

use super::{AsyncTodoOutcome, TodoAppView};

/// 大模型拆解出的单条待办草稿（供用户确认勾选后原子落盘 TodoStore）
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiTodoDraft {
    pub selected: bool,
    pub title: String,
    pub due_date: String,
    pub reminder_at: String,
    pub recurrence: RecurrenceRule,
    pub important: bool,
    pub in_my_day: bool,
    pub list_hint: String,
    pub tags: Vec<String>,
    pub steps: Vec<String>,
    pub note: String,
}

/// 详情页 AI 拆解出的单条建议步骤
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct AiStepSuggestion {
    pub selected: bool,
    pub title: String,
}

/// 待办 AI 双引擎 UI 状态（收纳于 TodoAppView.ai_state，严守 mod.rs 行数棘轮）
#[derive(Debug, Clone, Default)]
pub struct TodoAiState {
    pub parse_panel_open: bool,
    pub parse_loading: bool,
    pub parse_prompt: String,
    pub parse_drafts: Vec<AiTodoDraft>,
    pub parse_error: Option<String>,
    pub parse_not_configured: bool,
    pub parse_model_badge: Option<String>,

    pub breakdown_task_id: Option<String>,
    pub breakdown_loading: bool,
    pub breakdown_steps: Vec<AiStepSuggestion>,
    pub breakdown_error: Option<String>,
    pub breakdown_not_configured: bool,
    pub breakdown_model_badge: Option<String>,
}

/// 异步 AI RPC 结果载荷
#[derive(Debug, Clone)]
pub struct AiParseOutcome {
    pub drafts: Vec<AiTodoDraft>,
    pub model_badge: Option<String>,
    pub error: Option<String>,
    pub not_configured: bool,
}

#[derive(Debug, Clone)]
pub struct AiBreakdownOutcome {
    pub task_id: String,
    pub steps: Vec<String>,
    pub model_badge: Option<String>,
    pub error: Option<String>,
    pub not_configured: bool,
}

/// 纯函数：将 `todo.aiParse` RPC JSON 解析为结构化待办草稿列表
pub fn parse_ai_parse_rpc_response(resp: &Value) -> AiParseOutcome {
    let ok = resp.get("success").and_then(Value::as_bool).unwrap_or(false);
    let provider = resp
        .get("providerName")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let model = resp
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let model_badge = match (provider.is_empty(), model.is_empty()) {
        (false, false) => Some(format!("{provider} · {model}")),
        (true, false) => Some(model.to_string()),
        (false, true) => Some(provider.to_string()),
        (true, true) => None,
    };

    if !ok {
        let code = resp
            .get("errorCode")
            .and_then(Value::as_str)
            .unwrap_or("");
        let not_configured = code == "LLM_NOT_CONFIGURED";
        let err_msg = if not_configured {
            i18n::tr_zh_str("尚未配置通用 AI 大模型（请前往「文本识别与翻译」配置 OpenAI 兼容 / Claude / 本地 Ollama）")
        } else {
            let raw = resp
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            i18n::tr_zh_fmt_str("AI 解析失败：{{reason}}", &[("reason", raw)])
        };
        return AiParseOutcome {
            drafts: Vec::new(),
            model_badge,
            error: Some(err_msg),
            not_configured,
        };
    }

    let mut drafts = Vec::new();
    if let Some(arr) = resp.get("tasks").and_then(Value::as_array) {
        for item in arr {
            let title = item
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .unwrap_or("")
                .to_string();
            if title.is_empty() {
                continue;
            }
            let due_date = item
                .get("due_date")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let reminder_at = item
                .get("reminder_at")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let recurrence = RecurrenceRule::from_str_loose(
                item.get("recurrence").and_then(Value::as_str).unwrap_or("none"),
            );
            let important = item
                .get("important")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let in_my_day = item
                .get("in_my_day")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let list_hint = item
                .get("list_hint")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let note = item
                .get("note")
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim()
                .to_string();
            let tags = item
                .get("tags")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            let steps = item
                .get("steps")
                .and_then(Value::as_array)
                .map(|a| {
                    a.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(str::to_string)
                        .collect()
                })
                .unwrap_or_default();
            drafts.push(AiTodoDraft {
                selected: true,
                title,
                due_date,
                reminder_at,
                recurrence,
                important,
                in_my_day,
                list_hint,
                tags,
                steps,
                note,
            });
        }
    }

    if drafts.is_empty() {
        return AiParseOutcome {
            drafts,
            model_badge,
            error: Some(i18n::tr_zh_str("AI 未能从文本中提取出有效待办条目")),
            not_configured: false,
        };
    }

    AiParseOutcome {
        drafts,
        model_badge,
        error: None,
        not_configured: false,
    }
}

/// 纯函数：将 `todo.aiBreakdown` RPC JSON 解析为步骤列表
pub fn parse_ai_breakdown_rpc_response(task_id: String, resp: &Value) -> AiBreakdownOutcome {
    let ok = resp.get("success").and_then(Value::as_bool).unwrap_or(false);
    let provider = resp
        .get("providerName")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let model = resp
        .get("model")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim();
    let model_badge = match (provider.is_empty(), model.is_empty()) {
        (false, false) => Some(format!("{provider} · {model}")),
        (true, false) => Some(model.to_string()),
        (false, true) => Some(provider.to_string()),
        (true, true) => None,
    };

    if !ok {
        let code = resp
            .get("errorCode")
            .and_then(Value::as_str)
            .unwrap_or("");
        let not_configured = code == "LLM_NOT_CONFIGURED";
        let err_msg = if not_configured {
            i18n::tr_zh_str("尚未配置通用 AI 大模型（请前往「文本识别与翻译」配置 OpenAI 兼容 / Claude / 本地 Ollama）")
        } else {
            let raw = resp
                .get("error")
                .and_then(Value::as_str)
                .unwrap_or("unknown error");
            i18n::tr_zh_fmt_str("AI 拆解步骤失败：{{reason}}", &[("reason", raw)])
        };
        return AiBreakdownOutcome {
            task_id,
            steps: Vec::new(),
            model_badge,
            error: Some(err_msg),
            not_configured,
        };
    }

    let steps: Vec<String> = resp
        .get("steps")
        .and_then(Value::as_array)
        .map(|a| {
            a.iter()
                .filter_map(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(str::to_string)
                .collect()
        })
        .unwrap_or_default();

    if steps.is_empty() {
        return AiBreakdownOutcome {
            task_id,
            steps,
            model_badge,
            error: Some(i18n::tr_zh_str("AI 未返回可追加的子步骤")),
            not_configured: false,
        };
    }

    AiBreakdownOutcome {
        task_id,
        steps,
        model_badge,
        error: None,
        not_configured: false,
    }
}

/// 纯函数：将自然语言 `@清单名` 提示匹配到实际清单 ID（支持「我的一天」「收集箱」与自定义清单模糊匹配）
pub fn resolve_list_hint_to_target(
    hint: &str,
    custom_lists: &[TodoList],
    fallback_list_id: &str,
    fallback_in_my_day: bool,
) -> (String, bool) {
    let trimmed = hint.trim();
    if trimmed.is_empty() {
        return (fallback_list_id.to_string(), fallback_in_my_day);
    }
    let low = trimmed.to_ascii_lowercase();
    if matches!(low.as_str(), "my_day" | "myday" | "today") || trimmed == "我的一天" {
        return (LIST_TASKS.to_string(), true);
    }
    if matches!(low.as_str(), "tasks" | "inbox") || trimmed == "收集箱" || trimmed == "任务" {
        return (LIST_TASKS.to_string(), fallback_in_my_day);
    }
    if let Some(exact) = custom_lists
        .iter()
        .find(|l| l.name.trim().eq_ignore_ascii_case(trimmed))
    {
        return (exact.id.clone(), fallback_in_my_day);
    }
    if let Some(partial) = custom_lists
        .iter()
        .find(|l| l.name.to_ascii_lowercase().contains(&low))
    {
        return (partial.id.clone(), fallback_in_my_day);
    }
    (fallback_list_id.to_string(), fallback_in_my_day)
}

/// 渲染 0ms 离线自然语言实时预览胶囊条（主待办底栏 + 极速录入浮窗共用）
pub fn render_nlp_preview_chips(
    parsed: &NlpParseResult,
    pal: GpuiPalette,
) -> Option<impl IntoElement> {
    if parsed.chips.is_empty() && !parsed.is_ai_command {
        return None;
    }

    let mut row = h_dir()
        .w_full()
        .flex_wrap()
        .gap(px(5.0))
        .items_center();

    for chip in &parsed.chips {
        let (icon, fg, bg_rgb) = match chip.kind {
            NlpChipKind::DueDate => ("calendar", pal.accent_text, 0x2563EB),
            NlpChipKind::Reminder => ("alarm-clock", pal.warning, 0xD97706),
            NlpChipKind::Recurrence => ("repeat", pal.success, 0x16A34A),
            NlpChipKind::Important => ("star", pal.warning, 0xEA580C),
            NlpChipKind::List => ("list", pal.accent_text, 0x0EA5E9),
            NlpChipKind::Tag => ("list-filter", pal.text_secondary, 0x64748B),
            NlpChipKind::AiCommand => ("sparkles", pal.accent_text, 0x7C3AED),
        };
        row = row.child(
            h_dir()
                .px(px(6.5))
                .py(px(2.0))
                .rounded(px(99.0))
                .bg(hex_alpha(bg_rgb, if pal.dark { 0x28 } else { 0x16 }))
                .gap(px(3.5))
                .items_center()
                .child(lucide_svg(icon, 10.5).flex_shrink_0().text_color(fg))
                .child(
                    div()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(fg)
                        .whitespace_nowrap()
                        .child(chip.label.clone()),
                ),
        );
    }

    Some(row)
}

impl TodoAppView {
    /// 智能新增入口：自动分流 `#AI <文本>`（走异步大模型拆解）与普通口语（0ms 离线 NLP 零延迟解析）
    pub(super) fn add_new_task_smart(&mut self, raw: &str, cx: &mut Context<Self>) -> bool {
        let normalized_raw = raw.replace("\r\n", "\n").replace('\r', "\n");
        let trimmed = normalized_raw.trim();
        if trimmed.is_empty() {
            return false;
        }

        let known_lists: Vec<String> = self
            .store
            .database()
            .lists
            .iter()
            .map(|l| l.name.clone())
            .collect();
        let parsed = parse_natural_todo_now(trimmed, &known_lists);
        if parsed.is_ai_command {
            let prompt = parsed.ai_prompt.trim().to_string();
            if prompt.is_empty() {
                self.status_notice = Some(i18n::tr_zh_str("请在 #AI 后输入要拆解的内容或会议纪要"));
                return false;
            }
            self.trigger_ai_parse_prompt(&prompt, cx);
            return true;
        }

        let default_list_id = match self.active_view.as_str() {
            LIST_MY_DAY | LIST_IMPORTANT | LIST_PLANNED | LIST_ASSIGNED | LIST_ATTENTION
            | LIST_ALL | LIST_COMPLETED => LIST_TASKS.to_string(),
            other => other.to_string(),
        };
        let (resolved_list_id, resolved_my_day) = resolve_list_hint_to_target(
            parsed.target_list_name.as_deref().unwrap_or(""),
            &self.store.database().lists,
            &default_list_id,
            self.active_view == LIST_MY_DAY || parsed.in_my_day,
        );

        let final_title = if parsed.clean_title.trim().is_empty() {
            trimmed.to_string()
        } else {
            parsed.clean_title.clone()
        };
        let due_date = if !parsed.due_date.is_empty() {
            parsed.due_date
        } else if self.active_view == LIST_PLANNED {
            today_iso_date()
        } else {
            String::new()
        };
        let reminder_at = parsed.reminder_at;

        let params = QuickAddParams {
            title: final_title,
            list_id: resolved_list_id,
            in_my_day: resolved_my_day,
            important: self.active_view == LIST_IMPORTANT || parsed.important,
            due_date,
            reminder_at,
            recurrence: parsed.recurrence,
            recurrence_interval: parsed.recurrence_interval.max(1),
            recurrence_weekdays: parsed.recurrence_weekdays,
            extra_tags: parsed.tags,
            assignee: if self.active_view == LIST_ASSIGNED {
                i18n::tr_zh_str("待指派")
            } else {
                String::new()
            },
            ..Default::default()
        };

        match self.store.add_task(params) {
            Ok(task) => {
                let summary = task.title.lines().next().unwrap_or(&task.title);
                self.status_notice = Some(i18n::tr_zh_fmt_str(
                    "已创建任务「{{title}}」",
                    &[("title", summary)],
                ));
                true
            }
            Err(e) => {
                self.report_store_error(&e);
                false
            }
        }
    }

    /// 触发后台异步 `todo.aiParse` RPC（绝不阻塞 GPUI 渲染主线程）
    pub(super) fn trigger_ai_parse_prompt(&mut self, prompt: &str, cx: &mut Context<Self>) {
        let clean = prompt.trim().to_string();
        if clean.is_empty() {
            return;
        }
        self.ai_state.parse_panel_open = true;
        self.ai_state.parse_loading = true;
        self.ai_state.parse_prompt = clean.clone();
        self.ai_state.parse_drafts.clear();
        self.ai_state.parse_error = None;
        self.ai_state.parse_not_configured = false;

        if !is_ipc_connected() {
            self.ai_state.parse_loading = false;
            self.ai_state.parse_error = Some(i18n::tr_zh_str("离线预览模式下无法调用后端 AI 服务"));
            cx.notify();
            return;
        }

        let now = Local::now();
        let today = now.format("%Y-%m-%d").to_string();
        let weekday = format!("{:?}", now.weekday());
        let list_names: Vec<String> = self
            .store
            .database()
            .lists
            .iter()
            .map(|l| l.name.clone())
            .collect();
        let lang = i18n::locale_code();
        let queue = self.async_outcomes.clone();
        call_rpc(
            "todo",
            "todo.aiParse",
            json!({
                "text": clean,
                "today": today,
                "weekday": weekday,
                "lists": list_names,
                "language": lang,
            }),
            move |val| {
                let outcome = parse_ai_parse_rpc_response(&val);
                Self::push_async_outcome(&queue, AsyncTodoOutcome::AiParseFinished(outcome));
            },
        );
        self.spawn_async_outcome_poller(cx, 1200);
        cx.notify();
    }

    /// 触发详情页后台异步 `todo.aiBreakdown` RPC
    pub(super) fn trigger_ai_breakdown_task(&mut self, task_id: &str, cx: &mut Context<Self>) {
        let Some(task) = self.store.get_task(task_id).cloned() else {
            return;
        };
        self.ai_state.breakdown_task_id = Some(task.id.clone());
        self.ai_state.breakdown_loading = true;
        self.ai_state.breakdown_steps.clear();
        self.ai_state.breakdown_error = None;
        self.ai_state.breakdown_not_configured = false;

        if !is_ipc_connected() {
            self.ai_state.breakdown_loading = false;
            self.ai_state.breakdown_error =
                Some(i18n::tr_zh_str("离线预览模式下无法调用后端 AI 服务"));
            cx.notify();
            return;
        }

        let tid = task.id.clone();
        let title = task.title.clone();
        let note = task.note.clone();
        let existing_steps: Vec<String> = task.steps.iter().map(|s| s.title.clone()).collect();
        let lang = i18n::locale_code();
        let queue = self.async_outcomes.clone();
        call_rpc(
            "todo",
            "todo.aiBreakdown",
            json!({
                "title": title,
                "note": note,
                "existingSteps": existing_steps,
                "language": lang,
            }),
            move |val| {
                let outcome = parse_ai_breakdown_rpc_response(tid.clone(), &val);
                Self::push_async_outcome(&queue, AsyncTodoOutcome::AiBreakdownFinished(outcome));
            },
        );
        self.spawn_async_outcome_poller(cx, 1200);
        cx.notify();
    }

    pub(super) fn apply_ai_parse_outcome(&mut self, out: AiParseOutcome) {
        self.ai_state.parse_loading = false;
        self.ai_state.parse_model_badge = out.model_badge;
        self.ai_state.parse_error = out.error;
        self.ai_state.parse_not_configured = out.not_configured;
        self.ai_state.parse_drafts = out.drafts;
    }

    pub(super) fn apply_ai_breakdown_outcome(&mut self, out: AiBreakdownOutcome) {
        if self.ai_state.breakdown_task_id.as_deref() != Some(out.task_id.as_str()) {
            return;
        }
        self.ai_state.breakdown_loading = false;
        self.ai_state.breakdown_model_badge = out.model_badge;
        self.ai_state.breakdown_error = out.error;
        self.ai_state.breakdown_not_configured = out.not_configured;
        self.ai_state.breakdown_steps = out
            .steps
            .into_iter()
            .map(|title| AiStepSuggestion {
                selected: true,
                title,
            })
            .collect();
    }

    fn commit_selected_ai_drafts(&mut self, cx: &mut Context<Self>) {
        let default_list_id = match self.active_view.as_str() {
            LIST_MY_DAY | LIST_IMPORTANT | LIST_PLANNED | LIST_ASSIGNED | LIST_ATTENTION
            | LIST_ALL | LIST_COMPLETED => LIST_TASKS.to_string(),
            other => other.to_string(),
        };
        let lists_snapshot = self.store.database().lists.clone();
        let selected: Vec<AiTodoDraft> = self
            .ai_state
            .parse_drafts
            .iter()
            .filter(|d| d.selected && !d.title.trim().is_empty())
            .cloned()
            .collect();

        let mut added = 0usize;
        for d in selected {
            let (list_id, in_my_day) = resolve_list_hint_to_target(
                &d.list_hint,
                &lists_snapshot,
                &default_list_id,
                d.in_my_day || self.active_view == LIST_MY_DAY,
            );
            let params = QuickAddParams {
                title: d.title,
                list_id,
                in_my_day,
                important: d.important || self.active_view == LIST_IMPORTANT,
                due_date: d.due_date,
                reminder_at: d.reminder_at,
                recurrence: d.recurrence,
                recurrence_interval: 1,
                recurrence_weekdays: Vec::new(),
                extra_tags: d.tags,
                steps: d.steps,
                note: d.note,
                ..Default::default()
            };
            if self.store.add_task(params).is_ok() {
                added += 1;
            }
        }

        if added > 0 {
            let cnt = added.to_string();
            self.status_notice = Some(i18n::tr_zh_fmt_str(
                "AI 已批量创建 {{count}} 条待办",
                &[("count", &cnt)],
            ));
            self.ai_state.parse_panel_open = false;
            self.ai_state.parse_drafts.clear();
            self.ai_state.parse_error = None;
        }
        cx.notify();
    }

    fn commit_selected_ai_steps(&mut self, task_id: &str, cx: &mut Context<Self>) {
        let picked: Vec<String> = self
            .ai_state
            .breakdown_steps
            .iter()
            .filter(|s| s.selected && !s.title.trim().is_empty())
            .map(|s| s.title.clone())
            .collect();
        let mut added = 0usize;
        for title in picked {
            if self.store.add_step(task_id, &title).is_ok() {
                added += 1;
            }
        }
        if added > 0 {
            let cnt = added.to_string();
            self.status_notice = Some(i18n::tr_zh_fmt_str(
                "已追加 {{count}} 个 AI 拆解步骤",
                &[("count", &cnt)],
            ));
            self.ai_state.breakdown_steps.clear();
            self.ai_state.breakdown_error = None;
            self.ai_state.breakdown_task_id = None;
        }
        cx.notify();
    }

    /// 渲染主画布顶部的 `#AI` 批量解析确认面板
    pub(super) fn render_ai_parse_panel(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected_count = self
            .ai_state
            .parse_drafts
            .iter()
            .filter(|d| d.selected)
            .count();
        let total_count = self.ai_state.parse_drafts.len();

        elevated_card(pal)
            .flex_shrink_0()
            .mx(px(18.0))
            .mt(px(10.0))
            .p(px(12.0))
            .gap(px(8.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                lucide_svg("sparkles", 14.5)
                                    .flex_shrink_0()
                                    .text_color(pal.accent_text),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::tr_zh("AI 智能拆解待办")),
                            )
                            .when_some(self.ai_state.parse_model_badge.clone(), |r, badge| {
                                r.child(
                                    div()
                                        .px(px(6.0))
                                        .py(px(1.5))
                                        .rounded(px(99.0))
                                        .bg(pal.surface_elevated)
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(badge),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id("todo-ai-parse-close")
                            .size(px(22.0))
                            .rounded(px(R_CONTROL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ai_state.parse_panel_open = false;
                                this.ai_state.parse_loading = false;
                                cx.notify();
                            }))
                            .child(lucide_svg("x", 13.0).text_color(pal.text_secondary)),
                    ),
            )
            .when(self.ai_state.parse_loading, |card| {
                card.child(
                    h_dir()
                        .py(px(8.0))
                        .gap(px(8.0))
                        .items_center()
                        .child(Spinner::new().color(pal.accent_text))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(i18n::tr_zh("正在调用大模型拆解任务与日期...")),
                        ),
                )
            })
            .when_some(self.ai_state.parse_error.clone(), |card, err| {
                card.child(
                    v_flex()
                        .gap(px(8.0))
                        .p(px(10.0))
                        .rounded(px(R_CONTROL))
                        .bg(hex_alpha(0xE11D48, if pal.dark { 0x24 } else { 0x10 }))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.danger)
                                .text_start_dir()
                                .child(err),
                        )
                        .when(self.ai_state.parse_not_configured, |box_el| {
                            box_el.child(
                                h_dir().child(
                                    t3k_button(
                                        "todo-ai-open-translate-settings",
                                        i18n::tr_zh("前往配置 AI 大模型"),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .px(spx(10.0))
                                    .text_size(fpx(TYPE_CAPTION))
                                    .on_click(cx.listener(|_, _, _, _| {
                                        push_host_command(HostUiCommand::ShowSettings {
                                            page: Some("ocr".to_string()),
                                            sub_tab: Some("translate".to_string()),
                                        });
                                    })),
                                ),
                            )
                        }),
                )
            })
            .when(!self.ai_state.parse_drafts.is_empty(), |card| {
                card.child(flat_divider(pal))
                    .child(
                        v_flex()
                            .w_full()
                            .max_h(px(210.0))
                            .gap(px(5.0))
                            .children(self.ai_state.parse_drafts.iter().enumerate().map(|(idx, d)| {
                                let due_str = d.due_date.clone();
                                let steps_len = d.steps.len();
                                h_dir()
                                    .id(SharedString::from(format!("ai-draft-{idx}")))
                                    .w_full()
                                    .px(px(8.0))
                                    .py(px(6.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .gap(px(8.0))
                                    .items_start()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Some(item) = this.ai_state.parse_drafts.get_mut(idx) {
                                            item.selected = !item.selected;
                                            cx.notify();
                                        }
                                    }))
                                    .child(
                                        div()
                                            .mt(px(2.0))
                                            .size(px(16.0))
                                            .flex_shrink_0()
                                            .rounded(px(4.0))
                                            .border_1()
                                            .border_color(if d.selected {
                                                pal.accent
                                            } else {
                                                pal.border_strong
                                            })
                                            .bg(if d.selected {
                                                pal.accent
                                            } else {
                                                gpui_kit::transparent_black()
                                            })
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .when(d.selected, |b| {
                                                b.child(
                                                    lucide_svg("check", 10.0)
                                                        .text_color(pal.on_accent),
                                                )
                                            }),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(2.5))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .text_start_dir()
                                                    .child(d.title.clone()),
                                            )
                                            .when(
                                                !due_str.is_empty()
                                                    || d.important
                                                    || steps_len > 0
                                                    || !d.tags.is_empty(),
                                                |col| {
                                                    let mut meta = Vec::new();
                                                    if !due_str.is_empty() {
                                                        meta.push(due_str.clone());
                                                    }
                                                    if d.important {
                                                        meta.push(i18n::tr_zh_str("重要"));
                                                    }
                                                    if steps_len > 0 {
                                                        let s = steps_len.to_string();
                                                        meta.push(i18n::tr_zh_fmt_str(
                                                            "{{count}} 个步骤",
                                                            &[("count", &s)],
                                                        ));
                                                    }
                                                    for tg in &d.tags {
                                                        meta.push(format!("#{tg}"));
                                                    }
                                                    col.child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_muted)
                                                            .text_start_dir()
                                                            .child(meta.join(" · ")),
                                                    )
                                                },
                                            ),
                                    )
                            })),
                    )
                    .child(
                        h_dir()
                            .w_full()
                            .pt(px(4.0))
                            .items_center()
                            .justify_between()
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_fmt(
                                        "已选 {{selected}}/{{total}} 条",
                                        &[
                                            ("selected", &selected_count.to_string()),
                                            ("total", &total_count.to_string()),
                                        ],
                                    )),
                            )
                            .child(
                                h_dir()
                                    .gap(px(6.0))
                                    .child(
                                        t3k_button(
                                            "todo-ai-parse-cancel",
                                            i18n::tr_zh("取消"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .px(spx(10.0))
                                        .text_size(fpx(TYPE_CAPTION))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.ai_state.parse_panel_open = false;
                                            cx.notify();
                                        })),
                                    )
                                    .child(
                                        t3k_button(
                                            "todo-ai-parse-commit",
                                            i18n::tr_zh("一键创建选中待办"),
                                            BTN_H_COMPACT,
                                        )
                                        .primary()
                                        .px(spx(12.0))
                                        .text_size(fpx(TYPE_CAPTION))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.commit_selected_ai_drafts(cx);
                                        })),
                                    ),
                            ),
                    )
            })
    }

    /// 渲染详情页子步骤卡底部的「AI 拆解步骤」按钮与建议确认区
    pub(super) fn render_ai_breakdown_section(
        &self,
        task: &TodoTask,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tid = task.id.clone();
        let tid_commit = task.id.clone();
        let active_for_this = self.ai_state.breakdown_task_id.as_deref() == Some(task.id.as_str());
        let loading = active_for_this && self.ai_state.breakdown_loading;
        let has_steps = active_for_this && !self.ai_state.breakdown_steps.is_empty();
        let err_opt = if active_for_this {
            self.ai_state.breakdown_error.clone()
        } else {
            None
        };
        let not_cfg = active_for_this && self.ai_state.breakdown_not_configured;

        v_flex()
            .w_full()
            .px(px(11.0))
            .pb(px(8.0))
            .gap(px(6.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .child(
                        h_dir()
                            .id("detail-ai-breakdown-btn")
                            .px(px(8.0))
                            .py(px(4.0))
                            .rounded(px(R_CONTROL))
                            .bg(hex_alpha(0x7C3AED, if pal.dark { 0x28 } else { 0x12 }))
                            .gap(px(5.0))
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(hex_alpha(0x7C3AED, if pal.dark { 0x3A } else { 0x20 })))
                            .tooltip(|w, cx| {
                                Tooltip::new(i18n::tr_zh("使用已配置的 AI 大模型自动拆解 3~7 个可执行子步骤"))
                                    .build(w, cx)
                            })
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if !this.ai_state.breakdown_loading {
                                    this.trigger_ai_breakdown_task(&tid, cx);
                                }
                            }))
                            .child(if loading {
                                Spinner::new().color(pal.accent_text).into_any_element()
                            } else {
                                lucide_svg("sparkles", 12.5)
                                    .flex_shrink_0()
                                    .text_color(pal.accent_text)
                                    .into_any_element()
                            })
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.accent_text)
                                    .child(if loading {
                                        i18n::tr_zh("AI 正在拆解步骤...")
                                    } else {
                                        i18n::tr_zh("AI 拆解步骤")
                                    }),
                            ),
                    ),
            )
            .when_some(err_opt, |col, err| {
                col.child(
                    v_flex()
                        .p(px(8.0))
                        .rounded(px(R_CONTROL))
                        .bg(hex_alpha(0xE11D48, if pal.dark { 0x24 } else { 0x10 }))
                        .gap(px(6.0))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.danger)
                                .text_start_dir()
                                .child(err),
                        )
                        .when(not_cfg, |b| {
                            b.child(
                                h_dir().child(
                                    t3k_button(
                                        "detail-ai-open-settings",
                                        i18n::tr_zh("前往配置 AI 大模型"),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .px(spx(10.0))
                                    .text_size(fpx(TYPE_CAPTION))
                                    .on_click(cx.listener(|_, _, _, _| {
                                        push_host_command(HostUiCommand::ShowSettings {
                                            page: Some("ocr".to_string()),
                                            sub_tab: Some("translate".to_string()),
                                        });
                                    })),
                                ),
                            )
                        }),
                )
            })
            .when(has_steps, |col| {
                col.child(
                    v_flex()
                        .p(px(8.0))
                        .rounded(px(R_CARD))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(pal.border_hairline)
                        .gap(px(5.0))
                        .children(self.ai_state.breakdown_steps.iter().enumerate().map(|(idx, s)| {
                            h_dir()
                                .id(SharedString::from(format!("ai-step-sug-{idx}")))
                                .gap(px(6.0))
                                .py(px(2.0))
                                .items_center()
                                .cursor_pointer()
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    if let Some(item) = this.ai_state.breakdown_steps.get_mut(idx) {
                                        item.selected = !item.selected;
                                        cx.notify();
                                    }
                                }))
                                .child(
                                    div()
                                        .size(px(14.0))
                                        .flex_shrink_0()
                                        .rounded(px(3.5))
                                        .border_1()
                                        .border_color(if s.selected {
                                            pal.accent
                                        } else {
                                            pal.border_strong
                                        })
                                        .bg(if s.selected {
                                            pal.accent
                                        } else {
                                            gpui_kit::transparent_black()
                                        })
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .when(s.selected, |b| {
                                            b.child(lucide_svg("check", 9.0).text_color(pal.on_accent))
                                        }),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .text_start_dir()
                                        .child(s.title.clone()),
                                )
                        }))
                        .child(
                            h_dir()
                                .pt(px(4.0))
                                .gap(px(6.0))
                                .justify_end()
                                .child(
                                    t3k_button(
                                        "detail-ai-steps-cancel",
                                        i18n::tr_zh("放弃"),
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .px(spx(10.0))
                                    .text_size(fpx(TYPE_CAPTION))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ai_state.breakdown_steps.clear();
                                        this.ai_state.breakdown_task_id = None;
                                        cx.notify();
                                    })),
                                )
                                .child(
                                    t3k_button(
                                        "detail-ai-steps-apply",
                                        i18n::tr_zh("追加选中步骤"),
                                        BTN_H_COMPACT,
                                    )
                                    .primary()
                                    .px(spx(10.0))
                                    .text_size(fpx(TYPE_CAPTION))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.commit_selected_ai_steps(&tid_commit, cx);
                                    })),
                                ),
                        ),
                )
            })
    }

    /// 渲染主画布底部输入框上方的 0ms 离线 NLP 实时胶囊提示条
    /// （#474 抗抖动：读取已提交快照 `composer_snapshot.nlp_text`，在 IME 组字态下完全冻结高度不顶移输入框）
    pub(super) fn render_bottom_nlp_preview(
        &self,
        pal: GpuiPalette,
        _cx: &Context<Self>,
    ) -> Option<impl IntoElement> {
        let trimmed = self.composer_snapshot.nlp_text.trim();
        if trimmed.is_empty() {
            return None;
        }
        let known_lists: Vec<String> = self
            .store
            .database()
            .lists
            .iter()
            .map(|l| l.name.clone())
            .collect();
        let parsed = parse_natural_todo_now(trimmed, &known_lists);
        render_nlp_preview_chips(&parsed, pal).map(|chips| {
            div()
                .w_full()
                .px(px(13.0))
                .pb(px(4.0))
                .child(chips)
        })
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn parses_ai_parse_and_breakdown_rpc_contracts_cleanly() {
        let ok_parse = json!({
            "success": true,
            "providerName": "Ollama",
            "model": "qwen2.5:7b",
            "tasks": [
                {
                    "title": "整理季度汇报",
                    "due_date": "2026-12-25",
                    "reminder_at": "2026-12-25T14:00",
                    "recurrence": "weekly",
                    "important": true,
                    "in_my_day": true,
                    "list_hint": "工作",
                    "tags": ["汇报"],
                    "steps": ["汇总数据", "审校PPT"],
                    "note": "发总监"
                }
            ]
        });
        let out = parse_ai_parse_rpc_response(&ok_parse);
        assert!(out.error.is_none());
        assert!(!out.not_configured);
        assert_eq!(out.model_badge.as_deref(), Some("Ollama · qwen2.5:7b"));
        assert_eq!(out.drafts.len(), 1);
        assert_eq!(out.drafts[0].title, "整理季度汇报");
        assert_eq!(out.drafts[0].recurrence, RecurrenceRule::Weekly);
        assert_eq!(out.drafts[0].steps.len(), 2);

        let not_cfg = json!({
            "success": false,
            "errorCode": "LLM_NOT_CONFIGURED",
            "error": "not_configured"
        });
        let out_err = parse_ai_parse_rpc_response(&not_cfg);
        assert!(out_err.not_configured);
        assert!(out_err.error.is_some());

        let ok_bd = json!({
            "success": true,
            "model": "gpt-4o-mini",
            "steps": ["梳理边界", "补回归测试", "执行门禁"]
        });
        let bd = parse_ai_breakdown_rpc_response("task_1".into(), &ok_bd);
        assert!(bd.error.is_none());
        assert_eq!(bd.steps.len(), 3);
    }

    #[test]
    fn resolves_list_hint_across_builtin_and_custom_lists() {
        let lists = vec![TodoList {
            id: "list_work".into(),
            name: "工作冲刺".into(),
            color: "blue".into(),
            icon: "list".into(),
            created_at: 0,
            position: String::new(),
            theme_id: String::new(),
            sort_by: tools3000_todo_engine::TodoSortBy::Default,
            sort_asc: false,
            group_id: String::new(),
        }];
        assert_eq!(
            resolve_list_hint_to_target("工作", &lists, LIST_TASKS, false),
            ("list_work".to_string(), false)
        );
        assert_eq!(
            resolve_list_hint_to_target("我的一天", &lists, "list_work", false),
            (LIST_TASKS.to_string(), true)
        );
    }
}
