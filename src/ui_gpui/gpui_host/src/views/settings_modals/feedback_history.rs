// ─────────────────────────────────────────────────────────────────────────────
// settings_modals/feedback_history.rs — 「我的反馈」进度追踪页签与未读红点辅助
//
// 职责：
//   1. 解析后端 `feedback.getHistory` / `feedback.refreshHistory` 返回的本地追踪记录；
//   2. 驱动反馈弹窗顶部「提交新反馈 / 我的反馈 (N)」双页签切换与自动已读推进；
//   3. 渲染每条免登录反馈的状态胶囊（处理中 / 作者已回复 / 已修复关闭 / 暂不计划）、
//      维护者最新回复微卡、打开 GitHub 原帖、单条移除与二次确认清空；
//   4. 为侧栏底部「反馈」按钮提供 0 后台轮询的未读计数读取与统一打开入口。
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

pub(in crate::views::settings_view) const FB_HISTORY_DOMAIN_KEY: &str = "_feedback_history";
pub(in crate::views::settings_view) const FB_ACTIVE_TAB_KEY: &str = "fb_active_tab";
pub(in crate::views::settings_view) const FB_TAB_SUBMIT: &str = "submit";
pub(in crate::views::settings_view) const FB_TAB_HISTORY: &str = "history";
pub(in crate::views::settings_view) const FB_HISTORY_REFRESHING_KEY: &str = "fb_history_refreshing";
pub(in crate::views::settings_view) const FB_HISTORY_AUTO_REFRESHED_KEY: &str =
    "fb_history_auto_refreshed";
pub(in crate::views::settings_view) const FB_HISTORY_CLEAR_CONFIRM_KEY: &str =
    "fb_history_clear_confirm";

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum FeedbackStatusKind {
    InProgress,
    Replied,
    Resolved,
    NotPlanned,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct TrackedFeedbackRecord {
    pub(super) issue_number: i64,
    pub(super) tracking_id: String,
    pub(super) issue_url: String,
    pub(super) title: String,
    pub(super) feedback_type: String,
    pub(super) submitted_at: String,
    pub(super) state: String,
    pub(super) state_reason: String,
    pub(super) comments_count: i64,
    pub(super) updated_at: String,
    pub(super) latest_reply_author: String,
    pub(super) latest_reply_is_maintainer: bool,
    pub(super) latest_reply_body: String,
    pub(super) latest_reply_at: String,
    pub(super) has_unread: bool,
}

impl TrackedFeedbackRecord {
    pub(super) fn status_kind(&self) -> FeedbackStatusKind {
        classify_feedback_status(
            &self.state,
            &self.state_reason,
            !self.latest_reply_body.trim().is_empty(),
        )
    }
}

#[derive(Debug, Clone, Default)]
pub(super) struct ParsedFeedbackHistory {
    pub(super) items: Vec<TrackedFeedbackRecord>,
    pub(super) unread_count: usize,
    pub(super) last_checked_at: String,
    pub(super) error_message: String,
}

pub(super) fn classify_feedback_status(
    state: &str,
    state_reason: &str,
    has_reply: bool,
) -> FeedbackStatusKind {
    if state.eq_ignore_ascii_case("closed") {
        if state_reason.eq_ignore_ascii_case("not_planned") {
            FeedbackStatusKind::NotPlanned
        } else {
            FeedbackStatusKind::Resolved
        }
    } else if has_reply {
        FeedbackStatusKind::Replied
    } else {
        FeedbackStatusKind::InProgress
    }
}

/// 将 ISO-8601 UTC 时间字符串转换至系统本地时区并精简为人类友好的 `YYYY-MM-DD HH:MM` 紧凑格式
pub(super) fn format_feedback_timestamp_short(raw: &str) -> String {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return String::new();
    }
    let localized = crate::views::settings_view::pages_system::format_utc_iso_or_http_to_local(trimmed);
    if localized.len() >= 16 && localized.as_bytes().get(10) == Some(&b' ') {
        localized[..16].to_string()
    } else if localized.len() >= 10 {
        localized[..10].to_string()
    } else {
        localized
    }
}

pub(super) fn parse_feedback_history_value(val: Option<&Value>) -> ParsedFeedbackHistory {
    let Some(obj) = val.and_then(Value::as_object) else {
        return ParsedFeedbackHistory::default();
    };
    let mut items = Vec::new();
    if let Some(arr) = obj.get("items").and_then(Value::as_array) {
        for entry in arr {
            let Some(m) = entry.as_object() else {
                continue;
            };
            let issue_number = m.get("issueNumber").and_then(Value::as_i64).unwrap_or(0);
            if issue_number <= 0 {
                continue;
            }
            let tracking_id = m
                .get("trackingId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .unwrap_or_else(|| format!("#{issue_number}"));
            let issue_url = m
                .get("issueUrl")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .unwrap_or_else(|| {
                    format!("https://github.com/yuan278501381/Tools3000/issues/{issue_number}")
                });
            let title = m
                .get("title")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .unwrap_or_else(|| tracking_id.clone());

            items.push(TrackedFeedbackRecord {
                issue_number,
                tracking_id,
                issue_url,
                title,
                feedback_type: m
                    .get("feedbackType")
                    .and_then(Value::as_str)
                    .unwrap_or("bug")
                    .to_string(),
                submitted_at: m
                    .get("submittedAt")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                state: m
                    .get("state")
                    .and_then(Value::as_str)
                    .unwrap_or("open")
                    .to_string(),
                state_reason: m
                    .get("stateReason")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                comments_count: m.get("commentsCount").and_then(Value::as_i64).unwrap_or(0),
                updated_at: m
                    .get("updatedAt")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                latest_reply_author: m
                    .get("latestReplyAuthor")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                latest_reply_is_maintainer: m
                    .get("latestReplyIsMaintainer")
                    .and_then(Value::as_bool)
                    .unwrap_or(false),
                latest_reply_body: m
                    .get("latestReplyBody")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                latest_reply_at: m
                    .get("latestReplyAt")
                    .and_then(Value::as_str)
                    .unwrap_or("")
                    .to_string(),
                has_unread: m.get("hasUnread").and_then(Value::as_bool).unwrap_or(false),
            });
        }
    }

    let computed_unread = items.iter().filter(|it| it.has_unread).count();
    let unread_count = obj
        .get("unreadCount")
        .and_then(Value::as_u64)
        .map(|n| n as usize)
        .unwrap_or(computed_unread)
        .max(computed_unread);

    let last_checked_at = obj
        .get("lastCheckedAt")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let error_message = obj
        .get("errorMessage")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();

    ParsedFeedbackHistory {
        items,
        unread_count,
        last_checked_at,
        error_message,
    }
}

fn localized_feedback_type_label(fb_type: &str) -> SharedString {
    match fb_type {
        "feature" => i18n::t_or("", "功能建议", "Feature Request"),
        "performance" => i18n::t_or("", "性能与内存", "Performance & Memory"),
        "other" => i18n::t_or("", "其他反馈", "Other"),
        _ => i18n::t_or("", "功能缺陷", "Bug Report"),
    }
}

impl SettingsAppView {
    pub(in crate::views::settings_view) fn feedback_history_unread_count(&self) -> usize {
        parse_feedback_history_value(self.domains.get(FB_HISTORY_DOMAIN_KEY)).unread_count
    }

    pub(in crate::views::settings_view) fn feedback_history_total_count(&self) -> usize {
        parse_feedback_history_value(self.domains.get(FB_HISTORY_DOMAIN_KEY))
            .items
            .len()
    }

    pub(in crate::views::settings_view) fn is_feedback_history_tab(&self) -> bool {
        self.ui_strings
            .get(FB_ACTIVE_TAB_KEY)
            .map(String::as_str)
            == Some(FB_TAB_HISTORY)
    }

    /// 统一打开反馈弹窗：若有未读进展直达「我的反馈」并自动标记已读，否则默认进入「提交新反馈」
    pub(in crate::views::settings_view) fn open_feedback_modal(&mut self, cx: &mut Context<Self>) {
        self.feedback_result = None;
        self.ui_flags.remove(FB_HISTORY_CLEAR_CONFIRM_KEY);
        let snap = parse_feedback_history_value(self.domains.get(FB_HISTORY_DOMAIN_KEY));
        if snap.unread_count > 0 {
            self.ui_strings
                .insert(FB_ACTIVE_TAB_KEY.into(), FB_TAB_HISTORY.into());
            self.mark_feedback_history_read(cx);
        } else {
            self.ui_strings
                .insert(FB_ACTIVE_TAB_KEY.into(), FB_TAB_SUBMIT.into());
        }
        if is_ipc_connected() {
            if !snap.items.is_empty() {
                self.trigger_feedback_history_refresh(false, cx);
            } else {
                self.fetch_rpc_into(FB_HISTORY_DOMAIN_KEY, "feedback.getHistory", json!({}), cx);
            }
        }
        self.active_modal = Some(ActiveModal::Feedback);
        cx.notify();
    }

    pub(in crate::views::settings_view) fn switch_to_feedback_history_tab(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        self.ui_strings
            .insert(FB_ACTIVE_TAB_KEY.into(), FB_TAB_HISTORY.into());
        self.ui_flags.remove(FB_HISTORY_CLEAR_CONFIRM_KEY);
        self.ui_flags.insert("fb_preview_open".into(), false);
        let snap = parse_feedback_history_value(self.domains.get(FB_HISTORY_DOMAIN_KEY));
        if snap.unread_count > 0 {
            self.mark_feedback_history_read(cx);
        }
        if is_ipc_connected() && !snap.items.is_empty() {
            self.trigger_feedback_history_refresh(false, cx);
        }
        cx.notify();
    }

    pub(in crate::views::settings_view) fn trigger_feedback_history_refresh(
        &mut self,
        force: bool,
        cx: &mut Context<Self>,
    ) {
        if !is_ipc_connected() {
            return;
        }
        if self
            .ui_flags
            .get(FB_HISTORY_REFRESHING_KEY)
            .copied()
            .unwrap_or(false)
        {
            return;
        }
        self.ui_flags.insert(FB_HISTORY_REFRESHING_KEY.into(), true);
        self.fetch_rpc_into(
            FB_HISTORY_DOMAIN_KEY,
            "feedback.refreshHistory",
            json!({ "force": force }),
            cx,
        );
        cx.notify();
    }

    pub(in crate::views::settings_view) fn mark_feedback_history_read(
        &mut self,
        cx: &mut Context<Self>,
    ) {
        if let Some(Value::Object(map)) = self.domains.get_mut(FB_HISTORY_DOMAIN_KEY) {
            map.insert("unreadCount".into(), json!(0));
            if let Some(Value::Array(items)) = map.get_mut("items") {
                for item in items.iter_mut() {
                    if let Value::Object(m) = item {
                        m.insert("hasUnread".into(), json!(false));
                    }
                }
            }
        }
        if is_ipc_connected() {
            self.fetch_rpc_into(
                FB_HISTORY_DOMAIN_KEY,
                "feedback.markHistoryRead",
                json!({}),
                cx,
            );
        }
    }

    /// 渲染弹窗顶部「提交新反馈 / 我的反馈 (N)」分段切换条（含未读徽章）
    pub(super) fn render_feedback_tab_strip(
        &mut self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let is_history = self.is_feedback_history_tab();
        let total = self.feedback_history_total_count();
        let unread = self.feedback_history_unread_count();

        let my_label: SharedString = if total > 0 {
            fmt_bilingual(
                "我的反馈 ({{count}})",
                "My Feedback ({{count}})",
                &[("count", &total.to_string())],
            )
            .into()
        } else {
            i18n::t_or("", "我的反馈", "My Feedback")
        };

        let tab_btn = |id: &'static str,
                       icon: &'static str,
                       label: SharedString,
                       active: bool,
                       unread_badge: usize| {
            h_dir()
                .id(id)
                .h(px(28.0))
                .px(px(11.0))
                .rounded(px(R_CONTROL))
                .items_center()
                .gap(px(6.0))
                .cursor_pointer()
                .when(active, |d| {
                    d.bg(pal.surface_bg)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .shadow(pill_shadows(pal.dark))
                })
                .when(!active, |d| d.hover(move |s| s.bg(pal.wash)))
                .child(lucide_svg(icon, 13.0).text_color(if active {
                    pal.accent_text
                } else {
                    pal.text_muted
                }))
                .child(
                    div()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(if active {
                            FontWeight::SEMIBOLD
                        } else {
                            FontWeight::MEDIUM
                        })
                        .text_color(if active {
                            pal.text_primary
                        } else {
                            pal.text_secondary
                        })
                        .whitespace_nowrap()
                        .child(label),
                )
                .when(unread_badge > 0, |row| {
                    row.child(
                        div()
                            .h(px(16.0))
                            .min_w(px(16.0))
                            .px(px(4.5))
                            .rounded(px(99.0))
                            .bg(pal.accent)
                            .flex()
                            .items_center()
                            .justify_center()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(Hsla::from(rgb(0xFFFFFF)))
                            .child(unread_badge.to_string()),
                    )
                })
        };

        h_dir()
            .flex_shrink_0()
            .w_full()
            .items_center()
            .justify_between()
            .gap(px(8.0))
            .child(
                segmented_track(pal)
                    .child(
                        tab_btn(
                            "fb-tab-submit",
                            "message-square-plus",
                            i18n::t_or("", "提交新反馈", "New Feedback"),
                            !is_history,
                            0,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.ui_strings
                                .insert(FB_ACTIVE_TAB_KEY.into(), FB_TAB_SUBMIT.into());
                            this.ui_flags.remove(FB_HISTORY_CLEAR_CONFIRM_KEY);
                            cx.notify();
                        })),
                    )
                    .child(
                        tab_btn(
                            "fb-tab-history",
                            "message-square-text",
                            my_label,
                            is_history,
                            unread,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.switch_to_feedback_history_tab(cx);
                        })),
                    ),
            )
            .into_any_element()
    }

    /// 渲染「我的反馈」页签主体（顶部刷新与清空栏 + 空态或追踪卡片列表）
    pub(super) fn render_feedback_history_body(
        &mut self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        let rtl = is_rtl();
        let mono_font = resolved_mono_font_family(cx);
        let parsed = parse_feedback_history_value(self.domains.get(FB_HISTORY_DOMAIN_KEY));
        let refreshing = self
            .ui_flags
            .get(FB_HISTORY_REFRESHING_KEY)
            .copied()
            .unwrap_or(false);
        let clear_confirm = self
            .ui_flags
            .get(FB_HISTORY_CLEAR_CONFIRM_KEY)
            .copied()
            .unwrap_or(false);

        let last_checked_short = format_feedback_timestamp_short(&parsed.last_checked_at);
        let summary_line: SharedString = if parsed.items.is_empty() {
            i18n::t_or(
                "",
                "仅在本机保存您提交的公开单号，零账号登录与零后台轮询",
                "Stores only your submitted public issue numbers locally — zero login and zero background polling",
            )
        } else if !last_checked_short.is_empty() {
            fmt_bilingual(
                "已追踪 {{count}} 条免登录反馈 · 上次同步 {{time}}",
                "Tracking {{count}} instant feedback items · Last synced {{time}}",
                &[
                    ("count", &parsed.items.len().to_string()),
                    ("time", &last_checked_short),
                ],
            )
            .into()
        } else {
            fmt_bilingual(
                "已追踪 {{count}} 条免登录反馈",
                "Tracking {{count}} instant feedback items",
                &[("count", &parsed.items.len().to_string())],
            )
            .into()
        };

        v_flex()
            .w_full()
            .min_w_0()
            .when(rtl, |d| d.pl(px(6.0)))
            .when(!rtl, |d| d.pr(px(6.0)))
            .gap(px(10.0))
            // 顶部同步状态与操作条
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .px(px(11.0))
                    .py(px(8.0))
                    .rounded(px(R_CONTROL))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .whitespace_normal()
                            .text_start_dir()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .child(summary_line),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .items_center()
                            .gap(px(6.0))
                            .when(!parsed.items.is_empty(), |row| {
                                row.child(
                                    std_button(
                                        "fb-history-refresh",
                                        if refreshing {
                                            i18n::t_or("", "正在同步...", "Syncing...")
                                        } else {
                                            i18n::t_or("", "刷新进度", "Refresh Progress")
                                        },
                                        BTN_H_COMPACT,
                                    )
                                    .outline()
                                    .disabled(refreshing)
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ui_flags.remove(FB_HISTORY_CLEAR_CONFIRM_KEY);
                                        this.trigger_feedback_history_refresh(true, cx);
                                    })),
                                )
                                .child(if clear_confirm {
                                    std_button(
                                        "fb-history-clear-confirm",
                                        i18n::t_or("", "确认清空？", "Confirm Clear?"),
                                        BTN_H_COMPACT,
                                    )
                                    .danger()
                                    .icon(t3k_btn_icon("trash-2"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ui_flags.remove(FB_HISTORY_CLEAR_CONFIRM_KEY);
                                        if is_ipc_connected() {
                                            this.fetch_rpc_into(
                                                FB_HISTORY_DOMAIN_KEY,
                                                "feedback.clearHistory",
                                                json!({}),
                                                cx,
                                            );
                                        } else {
                                            this.domains.remove(FB_HISTORY_DOMAIN_KEY);
                                        }
                                        this.toast_text = Some((
                                            i18n::t_or_str(
                                                "",
                                                "已清空本机反馈追踪记录",
                                                "Cleared local feedback tracking history",
                                            ),
                                            false,
                                        ));
                                        cx.notify();
                                    }))
                                    .into_any_element()
                                } else {
                                    std_button(
                                        "fb-history-clear",
                                        i18n::t_or("", "清空记录", "Clear History"),
                                        BTN_H_COMPACT,
                                    )
                                    .ghost()
                                    .icon(t3k_btn_icon("trash-2"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.ui_flags
                                            .insert(FB_HISTORY_CLEAR_CONFIRM_KEY.into(), true);
                                        cx.notify();
                                    }))
                                    .into_any_element()
                                })
                            }),
                    ),
            )
            // 网络拉取失败时的非阻断提示条
            .when(!parsed.error_message.is_empty(), |col| {
                let err_hint = friendly_backend_error(&parsed.error_message);
                col.child(
                    h_dir()
                        .w_full()
                        .px(px(11.0))
                        .py(px(8.0))
                        .rounded(px(R_CONTROL))
                        .bg(hex_alpha(0xD97706, if pal.dark { 0x24 } else { 0x12 }))
                        .border_1()
                        .border_color(hex_alpha(0xD97706, if pal.dark { 0x54 } else { 0x3A }))
                        .items_center()
                        .gap(px(7.0))
                        .child(lucide_svg("circle-alert", 14.0).text_color(pal.warning))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .whitespace_normal()
                                .text_start_dir()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_secondary)
                                .child(fmt_bilingual(
                                    "进度同步暂未完成，当前展示上次缓存记录（{{reason}}）",
                                    "Progress sync could not complete; showing last cached records ({{reason}})",
                                    &[("reason", &err_hint)],
                                )),
                        ),
                )
            })
            // 空态或记录列表
            .child(if parsed.items.is_empty() {
                v_flex()
                    .w_full()
                    .py(px(34.0))
                    .px(px(20.0))
                    .rounded(px(R_CARD))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .items_center()
                    .justify_center()
                    .gap(px(10.0))
                    .child(
                        div()
                            .size(px(40.0))
                            .rounded(px(99.0))
                            .bg(pal.accent_soft)
                            .border_1()
                            .border_color(pal.accent_border)
                            .flex()
                            .items_center()
                            .justify_center()
                            .child(
                                lucide_svg("message-square-text", 19.0)
                                    .text_color(pal.accent_text),
                            ),
                    )
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(i18n::t_or(
                                "",
                                "暂无可追踪的免登录反馈记录",
                                "No Tracked Instant Feedback Yet",
                            )),
                    )
                    .child(
                        div()
                            .max_w(px(420.0))
                            .text_center()
                            .whitespace_normal()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .line_height(crate::typography::spx(18.0))
                            .text_color(pal.text_muted)
                            .child(i18n::t_or(
                                "",
                                "使用「免登录一键直提」提交反馈后，单号会自动保存在本机，可随时在此查看修复进度与作者回复。",
                                "After submitting via No-Login Instant Submit, your issue number is saved locally so you can check fix progress and author replies right here.",
                            )),
                    )
                    .child(
                        std_button(
                            "fb-history-go-submit",
                            i18n::t_or("", "去提交新反馈", "Submit New Feedback"),
                            BTN_H_STANDARD,
                        )
                        .primary()
                        .icon(t3k_btn_icon("message-square-plus"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.ui_strings
                                .insert(FB_ACTIVE_TAB_KEY.into(), FB_TAB_SUBMIT.into());
                            cx.notify();
                        })),
                    )
                    .into_any_element()
            } else {
                v_flex()
                    .w_full()
                    .min_w_0()
                    .gap(px(9.0))
                    .children(parsed.items.into_iter().map(|item| {
                        let status_kind = item.status_kind();
                        let (st_icon, st_label, st_fg, st_bg, st_border) = match status_kind {
                            FeedbackStatusKind::Resolved => (
                                "check-circle-2",
                                i18n::t_or("", "已修复关闭", "Resolved"),
                                pal.success,
                                hex_alpha(0x16A34A, if pal.dark { 0x26 } else { 0x14 }),
                                hex_alpha(0x16A34A, if pal.dark { 0x58 } else { 0x3C }),
                            ),
                            FeedbackStatusKind::NotPlanned => (
                                "ban",
                                i18n::t_or("", "暂不计划", "Not Planned"),
                                pal.text_muted,
                                pal.control_track,
                                pal.border_subtle,
                            ),
                            FeedbackStatusKind::Replied => (
                                "message-square-text",
                                if item.latest_reply_is_maintainer {
                                    i18n::t_or("", "作者已回复", "Author Replied")
                                } else {
                                    i18n::t_or("", "收到新回复", "New Reply")
                                },
                                pal.accent_text,
                                pal.accent_soft,
                                pal.accent_border,
                            ),
                            FeedbackStatusKind::InProgress => (
                                "clock",
                                i18n::t_or("", "处理中", "In Progress"),
                                pal.warning,
                                hex_alpha(0xD97706, if pal.dark { 0x24 } else { 0x12 }),
                                hex_alpha(0xD97706, if pal.dark { 0x52 } else { 0x38 }),
                            ),
                        };

                        let open_url = item.issue_url.clone();
                        let remove_num = item.issue_number;
                        let card_id = SharedString::from(format!("fb-hist-card-{}", item.issue_number));
                        let open_id = SharedString::from(format!("fb-hist-open-{}", item.issue_number));
                        let del_id = SharedString::from(format!("fb-hist-del-{}", item.issue_number));
                        let submitted_short = format_feedback_timestamp_short(&item.submitted_at);
                        let reply_time_short = format_feedback_timestamp_short(&item.latest_reply_at);
                        let has_reply = !item.latest_reply_body.trim().is_empty();
                        let type_label = localized_feedback_type_label(&item.feedback_type);

                        v_flex()
                            .id(card_id)
                            .w_full()
                            .min_w_0()
                            .p(px(12.0))
                            .rounded(px(R_CARD))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(if item.has_unread {
                                pal.accent_border
                            } else {
                                pal.border_hairline
                            })
                            .gap(px(8.0))
                            // 顶行：单号 + 状态胶囊 + 类型/提交时间 + 操作按钮
                            .child(
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .child(
                                        h_dir()
                                            .flex_1()
                                            .min_w_0()
                                            .items_center()
                                            .flex_wrap()
                                            .gap(px(6.5))
                                            .when(item.has_unread, |row| {
                                                row.child(
                                                    div()
                                                        .size(px(6.5))
                                                        .rounded(px(99.0))
                                                        .flex_shrink_0()
                                                        .bg(pal.accent),
                                                )
                                            })
                                            .child(
                                                div()
                                                    .px(px(7.5))
                                                    .py(px(1.5))
                                                    .rounded(px(99.0))
                                                    .flex_shrink_0()
                                                    .bg(pal.surface_elevated)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .font_family(mono_font.clone())
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(ltr_isolate(&item.tracking_id)),
                                            )
                                            .child(
                                                h_dir()
                                                    .px(px(8.0))
                                                    .py(px(1.5))
                                                    .rounded(px(99.0))
                                                    .flex_shrink_0()
                                                    .bg(st_bg)
                                                    .border_1()
                                                    .border_color(st_border)
                                                    .items_center()
                                                    .gap(px(4.0))
                                                    .child(lucide_svg(st_icon, 11.5).text_color(st_fg))
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(st_fg)
                                                            .child(st_label),
                                                    ),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(type_label),
                                            )
                                            .when(!submitted_short.is_empty(), |row| {
                                                row.child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_muted)
                                                        .child(ltr_isolate(&submitted_short)),
                                                )
                                            }),
                                    )
                                    .child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .items_center()
                                            .gap(px(4.0))
                                            .child(
                                                std_button(
                                                    open_id,
                                                    i18n::t_or("", "查看原帖", "Open Issue"),
                                                    BTN_H_COMPACT,
                                                )
                                                .outline()
                                                .icon(t3k_btn_icon("external-link"))
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    this.invoke_host_action(
                                                        "feedback.openExternalUrl",
                                                        json!({ "url": open_url, "bundlePath": "" }),
                                                        i18n::t_or_str(
                                                            "",
                                                            "已在浏览器中打开 GitHub Issue 页面",
                                                            "Opened GitHub Issue page in browser",
                                                        ),
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                icon_button(
                                                    del_id,
                                                    "trash-2",
                                                    i18n::t_or("", "从本机记录移除", "Remove from local history"),
                                                    BTN_H_COMPACT,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    if is_ipc_connected() {
                                                        this.fetch_rpc_into(
                                                            FB_HISTORY_DOMAIN_KEY,
                                                            "feedback.clearHistory",
                                                            json!({ "issueNumber": remove_num }),
                                                            cx,
                                                        );
                                                    }
                                                    cx.notify();
                                                })),
                                            ),
                                    ),
                            )
                            // 中行：问题标题
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .whitespace_normal()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .line_height(crate::typography::spx(19.0))
                                    .text_color(pal.text_primary)
                                    .child(item.title),
                            )
                            // 底行：最新维护者/人类回复微卡 或 待处理提示
                            .child(if has_reply {
                                let author_text = if item.latest_reply_author.is_empty() {
                                    i18n::t_or_str("", "项目维护者", "Maintainer")
                                } else {
                                    format!("@{}", item.latest_reply_author)
                                };
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .p(px(9.5))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .gap(px(8.5))
                                    .items_stretch()
                                    .child(
                                        div()
                                            .w(px(3.0))
                                            .flex_shrink_0()
                                            .rounded(px(99.0))
                                            .bg(if item.latest_reply_is_maintainer {
                                                pal.accent
                                            } else {
                                                pal.border_subtle
                                            }),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .items_start_dir()
                                            .gap(px(4.0))
                                            .child(
                                                h_dir()
                                                    .w_full()
                                                    .min_w_0()
                                                    .items_center()
                                                    .flex_wrap()
                                                    .gap(px(6.0))
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_primary)
                                                            .child(ltr_isolate(&author_text)),
                                                    )
                                                    .when(item.latest_reply_is_maintainer, |row| {
                                                        row.child(
                                                            div()
                                                                .px(px(6.0))
                                                                .py(px(1.0))
                                                                .rounded(px(99.0))
                                                                .bg(pal.accent_soft)
                                                                .border_1()
                                                                .border_color(pal.accent_border)
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.accent_text)
                                                                .child(i18n::t_or("", "作者", "Author")),
                                                        )
                                                    })
                                                    .when(!reply_time_short.is_empty(), |row| {
                                                        row.child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_muted)
                                                                .child(ltr_isolate(&reply_time_short)),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .min_w_0()
                                                    .whitespace_normal()
                                                    .text_start_dir()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .line_height(crate::typography::spx(18.0))
                                                    .text_color(pal.text_secondary)
                                                    .child(item.latest_reply_body),
                                            ),
                                    )
                                    .into_any_element()
                            } else {
                                h_dir()
                                    .w_full()
                                    .items_center()
                                    .gap(px(6.0))
                                    .child(lucide_svg("clock", 12.5).text_color(pal.text_muted))
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .whitespace_normal()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or(
                                                "",
                                                "暂未收到回复，作者处理后将在此同步展示进展",
                                                "No replies yet — progress will sync here once the author responds",
                                            )),
                                    )
                                    .into_any_element()
                            })
                    }))
                    .into_any_element()
            })
            .into_any_element()
    }

    /// 渲染「我的反馈」页签底栏
    pub(super) fn render_feedback_history_footer(
        &mut self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        h_dir()
            .flex_shrink_0()
            .pt(px(10.0))
            .border_t_1()
            .border_color(pal.divider)
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(8.0))
            .child(
                std_button(
                    "fb-history-open-all-issues",
                    i18n::t_or("", "前往 GitHub Issues", "Open GitHub Issues"),
                    BTN_H_STANDARD,
                )
                .ghost()
                .icon(t3k_btn_icon("external-link"))
                .on_click(cx.listener(|this, _, _, cx| {
                    this.invoke_host_action(
                        "system.openUrl",
                        json!({ "url": GITHUB_ISSUES_URL }),
                        i18n::t_or_str("", "已打开 GitHub Issues 页面", "Opened GitHub Issues page"),
                        cx,
                    );
                })),
            )
            .child(
                h_dir()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        std_button(
                            "fb-history-new-btn",
                            i18n::t_or("", "提交新反馈", "New Feedback"),
                            BTN_H_STANDARD,
                        )
                        .outline()
                        .icon(t3k_btn_icon("message-square-plus"))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.ui_strings
                                .insert(FB_ACTIVE_TAB_KEY.into(), FB_TAB_SUBMIT.into());
                            cx.notify();
                        })),
                    )
                    .child(
                        std_button(
                            "fb-history-close-btn",
                            i18n::t_or("common.close", "关闭", "Close"),
                            BTN_H_STANDARD,
                        )
                        .primary()
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.clear_feedback_heavy_cache();
                            this.active_modal = None;
                            cx.notify();
                        })),
                    ),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn feedback_status_classification_and_history_parsing() {
        assert_eq!(
            classify_feedback_status("open", "", false),
            FeedbackStatusKind::InProgress
        );
        assert_eq!(
            classify_feedback_status("open", "", true),
            FeedbackStatusKind::Replied
        );
        assert_eq!(
            classify_feedback_status("closed", "completed", false),
            FeedbackStatusKind::Resolved
        );
        assert_eq!(
            classify_feedback_status("closed", "not_planned", true),
            FeedbackStatusKind::NotPlanned
        );

        let expected_local =
            crate::views::settings_view::pages_system::format_utc_iso_or_http_to_local(
                "2026-12-20T09:45:12Z",
            );
        assert_eq!(
            format_feedback_timestamp_short("2026-12-20T09:45:12Z"),
            expected_local[..16]
        );
        assert_eq!(format_feedback_timestamp_short("2026-12-20"), "2026-12-20");
        assert_eq!(format_feedback_timestamp_short(""), "");

        let raw = json!({
            "ok": true,
            "unreadCount": 1,
            "lastCheckedAt": "2026-12-20T12:00:00Z",
            "items": [
                {
                    "issueNumber": 377,
                    "trackingId": "#377",
                    "title": "[Bug] 截图工具栏颜色",
                    "feedbackType": "bug",
                    "state": "closed",
                    "stateReason": "completed",
                    "latestReplyAuthor": "yuan278501381",
                    "latestReplyIsMaintainer": true,
                    "latestReplyBody": "已在 v1.7.12 修复",
                    "latestReplyAt": "2026-12-20T11:30:00Z",
                    "hasUnread": true
                },
                { "issueNumber": 0, "title": "ignored invalid" }
            ]
        });
        let parsed = parse_feedback_history_value(Some(&raw));
        assert_eq!(parsed.items.len(), 1);
        assert_eq!(parsed.unread_count, 1);
        assert_eq!(parsed.items[0].status_kind(), FeedbackStatusKind::Resolved);
        assert_eq!(
            parsed.items[0].issue_url,
            "https://github.com/yuan278501381/Tools3000/issues/377"
        );
    }

    #[test]
    fn feedback_history_unread_fallback_counts_unread_items_even_without_top_level_unread_count() {
        let raw = json!({
            "ok": true,
            "items": [
                {
                    "issueNumber": 372,
                    "trackingId": "#372",
                    "title": "[Feature] 示例",
                    "state": "open",
                    "latestReplyAuthor": "yuan278501381",
                    "latestReplyBody": "已更新",
                    "hasUnread": true
                },
                {
                    "issueNumber": 379,
                    "trackingId": "#379",
                    "title": "[Bug] 示例 2",
                    "state": "open",
                    "hasUnread": false
                }
            ]
        });
        let mut domains = std::collections::HashMap::new();
        domains.insert(FB_HISTORY_DOMAIN_KEY.to_string(), raw);
        let parsed = parse_feedback_history_value(domains.get(FB_HISTORY_DOMAIN_KEY));
        assert_eq!(parsed.items.len(), 2);
        assert_eq!(parsed.unread_count, 1);
        assert_eq!(parsed.items[0].status_kind(), FeedbackStatusKind::Replied);
        assert_eq!(parsed.items[1].status_kind(), FeedbackStatusKind::InProgress);
    }
}
