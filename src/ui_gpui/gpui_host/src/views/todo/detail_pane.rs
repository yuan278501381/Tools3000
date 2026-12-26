// ─────────────────────────────────────────────────────────────────────────────
// detail_pane.rs — 任务右侧详情抽屉（1:1 复刻并超越 Microsoft To Do 卡片式工作流）
//
// 信息架构（对标用户截图 1，同时保持 Arke × Things 3 高级通透质感）：
//   1. 任务主卡（多行标题 + 紧贴下方的强关联子步骤列表与「+ 添加步骤」直录行）+ 我的一天 / 重要星标；
//   2. 统一日程卡片组（1px 细线分隔 3 行）：提醒我 / 添加截止日期 / 重复；
//   3. 跟进人 / 责任人卡片（离线本地协作方案 A，支持历史联想与委派筛选）；
//   4. 附件卡片（方案 A：本地路径引用 + Ctrl+V 托管截图 + 拖拽文件挂载 + 缩略预览/打开/定位/移除）；
//   5. 多行备注卡（底部附精确到分的「更新日期 + 星期 + 时间」脚注）+ 固定底栏（「创建日期 + 星期 + 时间」与安全删除）。
// ─────────────────────────────────────────────────────────────────────────────

use std::path::PathBuf;

use chrono::{Datelike, Duration, Local, NaiveDate, TimeZone, Timelike, Weekday};
use gpui_kit::component::input::Textarea;
use gpui_kit::component::scroll::{Scrollbar, ScrollbarPlacement};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{v_flex, Sizable as _};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, img, px, Context, ExternalPaths, FontWeight, InteractiveElement as _, IntoElement,
    MouseButton, ObjectFit, ParentElement as _, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledImage as _, Window,
};
use tools3000_todo_engine::{
    parse_reminder_local_dt, DueUrgency, RecurrenceRule, TodoAttachment, TodoTask, LIST_TASKS,
};

use crate::assets_icons::lucide_svg;
use crate::i18n::{self, h_dir, is_rtl, ltr_isolate, RtlStyledExt};
use crate::theme_bridge::{hex_alpha, GpuiPalette};
use crate::ui_primitives::{
    flat_divider, fpx, lh_subhead_px, spx, t3k_input_bare, t3k_textarea, BTN_H_STANDARD, R_CARD,
    R_CONTROL, TYPE_SUBHEAD,
};

use super::{
    format_file_size, localized_weekday_short, localized_weekday_single, ActivePopover,
    TodoAppView,
};

/// 将 chrono `Weekday` 映射为本地化星期简写文案
pub(super) fn weekday_zh_short(w: Weekday) -> SharedString {
    localized_weekday_short(w)
}

/// 多语言人性化提醒时间展示与到点/逾期状态（自动支持 16 语种与 RTL BiDi 隔离）
pub(super) fn format_reminder_display_i18n(
    raw: &str,
    now: chrono::DateTime<Local>,
) -> Option<(String, bool)> {
    let dt = parse_reminder_local_dt(raw)?;
    let today = now.date_naive();
    let target_day = dt.date_naive();
    let hm = dt.format("%H:%M").to_string();
    let day_label = if target_day == today {
        i18n::tr_zh_fmt_str("今天 {{time}}", &[("time", &hm)])
    } else if target_day == today + Duration::days(1) {
        i18n::tr_zh_fmt_str("明天 {{time}}", &[("time", &hm)])
    } else if target_day == today - Duration::days(1) {
        i18n::tr_zh_fmt_str("昨天 {{time}}", &[("time", &hm)])
    } else if target_day.year() == today.year() {
        let m = target_day.month().to_string();
        let d = target_day.day().to_string();
        i18n::tr_zh_fmt_str(
            "{{month}}月{{day}}日 {{time}}",
            &[("month", &m), ("day", &d), ("time", &hm)],
        )
    } else {
        ltr_isolate(&format!("{} {hm}", target_day.format("%Y-%m-%d"))).to_string()
    };
    Some((day_label, dt <= now))
}

/// 多语言截止日期描述与紧急度判定（自动支持 16 语种与 RTL BiDi 隔离）
pub(super) fn describe_due_date_i18n(
    due_date: &str,
    today: NaiveDate,
    completed: bool,
) -> (String, DueUrgency) {
    let trimmed = due_date.trim();
    if trimmed.is_empty() {
        return (String::new(), DueUrgency::None);
    }
    let Some(due) = NaiveDate::parse_from_str(trimmed, "%Y-%m-%d").ok() else {
        return (
            ltr_isolate(trimmed).to_string(),
            if completed {
                DueUrgency::Archived
            } else {
                DueUrgency::Upcoming
            },
        );
    };
    if completed {
        let label = if due.year() == today.year() {
            let m = due.month().to_string();
            let d = due.day().to_string();
            i18n::tr_zh_fmt_str("{{month}}月{{day}}日", &[("month", &m), ("day", &d)])
        } else {
            ltr_isolate(&due.format("%Y-%m-%d").to_string()).to_string()
        };
        return (label, DueUrgency::Archived);
    }
    let delta = (due - today).num_days();
    if delta < 0 {
        let label = if delta == -1 {
            i18n::tr_zh_str("昨天逾期")
        } else {
            let days = (-delta).to_string();
            let date = ltr_isolate(&due.format("%m-%d").to_string());
            i18n::tr_zh_fmt_str(
                "逾期 {{days}} 天 · {{date}}",
                &[("days", &days), ("date", date.as_ref())],
            )
        };
        (label, DueUrgency::Overdue)
    } else if delta == 0 {
        (i18n::tr_zh_str("今天"), DueUrgency::Today)
    } else if delta == 1 {
        (i18n::tr_zh_str("明天"), DueUrgency::Tomorrow)
    } else {
        let wd = localized_weekday_short(due.weekday());
        let date_raw = if due.year() == today.year() {
            due.format("%m-%d").to_string()
        } else {
            due.format("%Y-%m-%d").to_string()
        };
        let date = ltr_isolate(&date_raw);
        (
            i18n::tr_zh_fmt_str(
                "{{date}} {{weekday}}",
                &[("date", date.as_ref()), ("weekday", wd.as_ref())],
            ),
            DueUrgency::Upcoming,
        )
    }
}

/// 多语言重复规则摘要
pub(super) fn format_recurrence_summary_i18n(
    rule: RecurrenceRule,
    interval: u32,
    weekdays: &[u8],
) -> String {
    let n = interval.max(1);
    let n_str = n.to_string();
    match rule {
        RecurrenceRule::None => i18n::tr_zh_str("不重复"),
        RecurrenceRule::Daily => {
            if n == 1 {
                i18n::tr_zh_str("每天")
            } else {
                i18n::tr_zh_fmt_str("每 {{count}} 天", &[("count", &n_str)])
            }
        }
        RecurrenceRule::Weekdays => i18n::tr_zh_str("工作日"),
        RecurrenceRule::Weekly => {
            let mut sorted: Vec<u8> = weekdays
                .iter()
                .copied()
                .filter(|&d| (1..=7).contains(&d))
                .collect();
            sorted.sort_unstable();
            sorted.dedup();
            let day_labels: Vec<String> = sorted
                .into_iter()
                .map(|d| localized_weekday_single(d).to_string())
                .collect();
            if day_labels.is_empty() {
                if n == 1 {
                    i18n::tr_zh_str("每周")
                } else {
                    i18n::tr_zh_fmt_str("每 {{count}} 周", &[("count", &n_str)])
                }
            } else {
                let joined = day_labels.join("、");
                if n == 1 {
                    i18n::tr_zh_fmt_str("每周（周{{days}}）", &[("days", &joined)])
                } else {
                    i18n::tr_zh_fmt_str(
                        "每 {{count}} 周（周{{days}}）",
                        &[("count", &n_str), ("days", &joined)],
                    )
                }
            }
        }
        RecurrenceRule::Monthly => {
            if n == 1 {
                i18n::tr_zh_str("每月")
            } else {
                i18n::tr_zh_fmt_str("每 {{count}} 月", &[("count", &n_str)])
            }
        }
        RecurrenceRule::Yearly => {
            if n == 1 {
                i18n::tr_zh_str("每年")
            } else {
                i18n::tr_zh_fmt_str("每 {{count}} 年", &[("count", &n_str)])
            }
        }
    }
}

/// `Esc` 逐级退出状态机纯裁决结果（单一事实源，便于防回退单元测试覆盖 #284 + #280）
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum TodoEscapeAction {
    ClosePopoverAndReleaseFocus,
    CancelRenameListAndReleaseFocus,
    CancelRenameGroupAndReleaseFocus,
    ReleaseInputFocusOnly,
    CloseSidebarDrawer,
    CloseImportPanel,
    CloseDetailPane,
    None,
}

/// 纯函数：判定 To Do 主窗按下 `Esc` 时的精确分级动作。
/// 核心铁律：任意文本输入框获焦时，第一下 `Esc` 仅退出输入态 (`ReleaseInputFocusOnly`)，
/// 绝不越级关闭详情抽屉或侧栏；退出输入态后按第二下 `Esc` 才收起详情面板。
#[allow(clippy::fn_params_excessive_bools)]
pub(super) fn resolve_todo_escape_action(
    has_active_popover: bool,
    renaming_list: bool,
    renaming_group: bool,
    any_text_input_focused: bool,
    sidebar_drawer_open: bool,
    import_panel_open: bool,
    has_selected_task: bool,
) -> TodoEscapeAction {
    if has_active_popover {
        TodoEscapeAction::ClosePopoverAndReleaseFocus
    } else if renaming_list {
        TodoEscapeAction::CancelRenameListAndReleaseFocus
    } else if renaming_group {
        TodoEscapeAction::CancelRenameGroupAndReleaseFocus
    } else if any_text_input_focused {
        TodoEscapeAction::ReleaseInputFocusOnly
    } else if sidebar_drawer_open {
        TodoEscapeAction::CloseSidebarDrawer
    } else if import_panel_open {
        TodoEscapeAction::CloseImportPanel
    } else if has_selected_task {
        TodoEscapeAction::CloseDetailPane
    } else {
        TodoEscapeAction::None
    }
}

/// 将全角数字与常见全角标点规范为半角 ASCII，方便中文输入法直接键入日期与时刻
fn normalize_fullwidth_datetime_chars(input: &str) -> String {
    input
        .trim()
        .chars()
        .map(|ch| match ch {
            '０'..='９' => char::from_u32((ch as u32) - ('０' as u32) + ('0' as u32)).unwrap_or(ch),
            '：' => ':',
            '－' | '—' | '–' => '-',
            '／' => '/',
            '．' | '。' => '.',
            _ => ch,
        })
        .collect()
}

/// 计算无现有提醒时的默认下一次提醒时刻：自然顺延 1 小时，彻底解除 21:00 硬上限，
/// 21:00~23:59 加班时段顺延至 22:xx/23:xx，跨午夜自动进位至次日 00:xx。
pub(super) fn default_next_reminder_dt(now: chrono::DateTime<Local>) -> (NaiveDate, u32, u32) {
    let next = now + Duration::hours(1);
    (next.date_naive(), next.hour(), next.minute())
}

/// 智能容错解析用户手动输入的时刻字符串：
/// - 标准 `HH:MM` / `H:MM` / `HH:M`（如 `22:30`、`23:55`、`00:15`、`9:05`）；
/// - 全角冒号 `22：30` 或点号 `22.30`；
/// - 4 位 `HHMM`（如 `2230`、`0015`）或 3 位 `HMM`（如 `930`）紧凑简写；
/// - 严格校验 `0 <= hour <= 23` 且 `0 <= minute <= 59`，非法输入一律返回 `None`。
pub(super) fn parse_custom_time_hhmm(input: &str) -> Option<(u32, u32)> {
    let norm = normalize_fullwidth_datetime_chars(input);
    if norm.is_empty() {
        return None;
    }
    if norm.contains(':') || norm.contains('.') {
        let sep = if norm.contains(':') { ':' } else { '.' };
        let mut parts = norm.split(sep);
        let h_str = parts.next()?.trim();
        let m_str = parts.next()?.trim();
        if parts.next().is_some() {
            return None;
        }
        if h_str.is_empty()
            || h_str.len() > 2
            || m_str.is_empty()
            || m_str.len() > 2
            || !h_str.bytes().all(|b| b.is_ascii_digit())
            || !m_str.bytes().all(|b| b.is_ascii_digit())
        {
            return None;
        }
        let hour: u32 = h_str.parse().ok()?;
        let minute: u32 = m_str.parse().ok()?;
        return (hour <= 23 && minute <= 59).then_some((hour, minute));
    }
    if !norm.bytes().all(|b| b.is_ascii_digit()) {
        return None;
    }
    match norm.len() {
        4 => {
            let hour: u32 = norm[0..2].parse().ok()?;
            let minute: u32 = norm[2..4].parse().ok()?;
            (hour <= 23 && minute <= 59).then_some((hour, minute))
        }
        3 => {
            let hour: u32 = norm[0..1].parse().ok()?;
            let minute: u32 = norm[1..3].parse().ok()?;
            (hour <= 23 && minute <= 59).then_some((hour, minute))
        }
        _ => None,
    }
}

/// 智能容错解析用户手动输入的日期字符串：
/// - 支持 `YYYY-MM-DD` / `YYYY/MM/DD` / `YYYY.MM.DD` / `YYYY-M-D` 与 8 位 `YYYYMMDD`；
/// - 通过 `NaiveDate::from_ymd_opt` 严格校验真实公历合法性（自动拦截 2 月 30 日等非法日期）。
pub(super) fn parse_custom_date_ymd(input: &str) -> Option<NaiveDate> {
    let norm = normalize_fullwidth_datetime_chars(input);
    if norm.is_empty() {
        return None;
    }
    if norm.len() == 8 && norm.bytes().all(|b| b.is_ascii_digit()) {
        let y: i32 = norm[0..4].parse().ok()?;
        let m: u32 = norm[4..6].parse().ok()?;
        let d: u32 = norm[6..8].parse().ok()?;
        if !(1970..=2199).contains(&y) {
            return None;
        }
        return NaiveDate::from_ymd_opt(y, m, d);
    }
    let sep = if norm.contains('-') {
        '-'
    } else if norm.contains('/') {
        '/'
    } else if norm.contains('.') {
        '.'
    } else {
        return None;
    };
    let mut parts = norm.split(sep);
    let y_str = parts.next()?.trim();
    let m_str = parts.next()?.trim();
    let d_str = parts.next()?.trim();
    if parts.next().is_some() {
        return None;
    }
    if y_str.len() != 4
        || m_str.is_empty()
        || m_str.len() > 2
        || d_str.is_empty()
        || d_str.len() > 2
        || !y_str.bytes().all(|b| b.is_ascii_digit())
        || !m_str.bytes().all(|b| b.is_ascii_digit())
        || !d_str.bytes().all(|b| b.is_ascii_digit())
    {
        return None;
    }
    let y: i32 = y_str.parse().ok()?;
    let m: u32 = m_str.parse().ok()?;
    let d: u32 = d_str.parse().ok()?;
    if !(1970..=2199).contains(&y) {
        return None;
    }
    NaiveDate::from_ymd_opt(y, m, d)
}

/// 格式化 Unix 毫秒时间戳为本地「YYYY年M月D日 周X HH:MM」（日期 + 星期几 + 精确到分）
pub(super) fn format_task_timestamp_zh(unix_ms: i64) -> Option<String> {
    if unix_ms <= 0 {
        return None;
    }
    let dt = Local.timestamp_millis_opt(unix_ms).single()?;
    let year = dt.year().to_string();
    let month = dt.month().to_string();
    let day = dt.day().to_string();
    let weekday = weekday_zh_short(dt.weekday());
    let time = format!("{:02}:{:02}", dt.hour(), dt.minute());
    Some(i18n::tr_zh_fmt_str(
        "{{year}}年{{month}}月{{day}}日 {{weekday}} {{time}}",
        &[
            ("year", &year),
            ("month", &month),
            ("day", &day),
            ("weekday", weekday.as_ref()),
            ("time", &time),
        ],
    ))
}

/// 格式化 Unix 毫秒时间戳为本地精确到秒的悬停详情文案（YYYY年M月D日 周X HH:MM:SS）
pub(super) fn format_task_timestamp_full_zh(unix_ms: i64) -> Option<String> {
    if unix_ms <= 0 {
        return None;
    }
    let dt = Local.timestamp_millis_opt(unix_ms).single()?;
    let year = dt.year().to_string();
    let month = dt.month().to_string();
    let day = dt.day().to_string();
    let weekday = weekday_zh_short(dt.weekday());
    let time = format!("{:02}:{:02}:{:02}", dt.hour(), dt.minute(), dt.second());
    Some(i18n::tr_zh_fmt_str(
        "{{year}}年{{month}}月{{day}}日 {{weekday}} {{time}}",
        &[
            ("year", &year),
            ("month", &month),
            ("day", &day),
            ("weekday", weekday.as_ref()),
            ("time", &time),
        ],
    ))
}

impl TodoAppView {
    /// 打开提醒编辑器前初始化自定义日期/时刻草稿并同步写入键盘编辑框（无现有提醒默认推后 1 小时，零 21:00 限制）
    pub(super) fn prepare_reminder_editor(
        &mut self,
        current_reminder_at: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if let Some(dt) = parse_reminder_local_dt(current_reminder_at) {
            self.rem_custom_date = dt.date_naive();
            self.rem_custom_hour = dt.hour();
            self.rem_custom_minute = dt.minute();
        } else {
            let (d, h, m) = default_next_reminder_dt(Local::now());
            self.rem_custom_date = d;
            self.rem_custom_hour = h;
            self.rem_custom_minute = m;
        }
        self.sync_reminder_inputs_from_draft(window, cx);
    }

    /// 将当前提醒日期/时刻草稿同步回显到键盘编辑输入框（步进按钮/快捷胶囊点击后调用）
    pub(super) fn sync_reminder_inputs_from_draft(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.rem_input_error = None;
        let date_str = self.rem_custom_date.format("%Y-%m-%d").to_string();
        let time_str = format!("{:02}:{:02}", self.rem_custom_hour, self.rem_custom_minute);
        self.rem_date_input
            .update(cx, |s, cx| s.set_value(date_str, window, cx));
        self.rem_time_input
            .update(cx, |s, cx| s.set_value(time_str, window, cx));
    }

    /// 校验键盘输入的自定义日期/时刻并落盘保存提醒（回车或点击「保存提醒」统一走此单一事实源）
    pub(super) fn apply_custom_reminder_from_inputs(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raw_date = self.rem_date_input.read(cx).value().to_string();
        let raw_time = self.rem_time_input.read(cx).value().to_string();
        let Some(date) = parse_custom_date_ymd(&raw_date) else {
            self.rem_input_error = Some(i18n::tr_zh_str("日期格式无效，请输入 YYYY-MM-DD"));
            self.rem_date_input.update(cx, |s, cx| s.focus(window, cx));
            cx.notify();
            return;
        };
        let Some((hour, minute)) = parse_custom_time_hhmm(&raw_time) else {
            self.rem_input_error = Some(i18n::tr_zh_str("时间格式无效，请输入 HH:MM（如 22:30）"));
            self.rem_time_input.update(cx, |s, cx| s.focus(window, cx));
            cx.notify();
            return;
        };
        self.rem_custom_date = date;
        self.rem_custom_hour = hour;
        self.rem_custom_minute = minute;
        self.rem_input_error = None;
        let formatted = format!("{} {:02}:{:02}", date.format("%Y-%m-%d"), hour, minute);
        if let Some(tid) = self.selected_task_id.clone() {
            match self.store.set_task_reminder(&tid, &formatted) {
                Ok(_) => {
                    self.status_notice = Some(i18n::tr_zh_fmt_str(
                        "已设定提醒：{{time}}",
                        &[("time", formatted.as_str())],
                    ));
                }
                Err(e) => self.report_store_error(&e),
            }
        }
        self.active_popover = ActivePopover::None;
        self.release_input_focus(window, cx);
    }

    pub(super) fn render_detail_pane(
        &self,
        task: &TodoTask,
        width_dip: f32,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tid_myday = task.id.clone();
        let tid_star = task.id.clone();
        let tid_drop = task.id.clone();
        let tid_clear_rem = task.id.clone();
        let tid_clear_due = task.id.clone();
        let tid_clear_rec = task.id.clone();
        let tid_clear_assignee = task.id.clone();
        let tid_browse_att = task.id.clone();
        let tid_paste_att = task.id.clone();
        let tid_del = task.id.clone();

        let now = Local::now();
        let today = now.date_naive();
        let reminder_info = format_reminder_display_i18n(&task.reminder_at, now);
        let (due_label, due_urgency) =
            describe_due_date_i18n(&task.due_date, today, task.completed);
        let has_recurrence = task.recurrence != RecurrenceRule::None;
        let rec_summary = format_recurrence_summary_i18n(
            task.recurrence,
            task.recurrence_interval,
            &task.recurrence_weekdays,
        );
        let has_assignee = !task.assignee.trim().is_empty();
        let list_name = self.resolve_list_display_name(&task.list_id);

        let due_open_date = NaiveDate::parse_from_str(&task.due_date, "%Y-%m-%d").unwrap_or(today);
        let due_open_y = due_open_date.year();
        let due_open_m = due_open_date.month();
        let cur_rec_rule = task.recurrence;
        let cur_rec_interval = task.recurrence_interval.max(1);
        let cur_rec_weekdays = task.recurrence_weekdays.clone();
        let cur_assignee = task.assignee.clone();
        let cur_reminder = task.reminder_at.clone();

        let card_box = |p: GpuiPalette| {
            v_flex()
                .w_full()
                .flex_shrink_0()
                .rounded(px(R_CARD))
                .bg(p.surface_bg)
                .border_1()
                .border_color(p.border_subtle)
                .overflow_hidden()
        };

        v_flex()
            .id("todo-detail-drawer")
            .w(px(width_dip))
            .h_full()
            .flex_shrink_0()
            .min_h_0()
            .bg(pal.popover_bg)
            .border_start_1()
            .border_color(pal.border_hairline)
            .overflow_hidden()
            // 支持直接将桌面/资源管理器文件拖放进右侧详情抽屉，零复制挂载为路径引用附件
            .on_drop(cx.listener(move |this, paths: &ExternalPaths, _, cx| {
                this.attach_dropped_paths(&tid_drop, paths.paths(), cx);
            }))
            // 抽屉顶栏
            .child(
                h_dir()
                    .h(px(44.0))
                    .flex_shrink_0()
                    .px(px(14.0))
                    .gap(px(8.0))
                    .items_center()
                    .justify_between()
                    .child(
                        h_dir()
                            .flex_1()
                            .gap(px(7.0))
                            .items_center()
                            .min_w_0()
                            .overflow_hidden()
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .text_start_dir()
                                    .child(i18n::tr_zh("任务详情")),
                            )
                            .child(
                                h_dir()
                                    .id("detail-move-list-pill")
                                    .min_w_0()
                                    .px(px(7.0))
                                    .py(px(2.0))
                                    .rounded(px(99.0))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .gap(px(4.0))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .tooltip(|w, cx| {
                                        Tooltip::new(i18n::tr_zh("移动任务到其他清单")).build(w, cx)
                                    })
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.toggle_popover(ActivePopover::MoveToList, cx);
                                    }))
                                    .child(
                                        lucide_svg("folder-input", 11.0)
                                            .flex_shrink_0()
                                            .text_color(pal.text_muted),
                                    )
                                    .child(
                                        div()
                                            .max_w(px(110.0))
                                            .min_w_0()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .overflow_x_hidden()
                                            .text_ellipsis()
                                            .whitespace_nowrap()
                                            .child(list_name),
                                    ),
                            ),
                    )
                    .child(
                        div()
                            .id("close-detail")
                            .size(px(24.0))
                            .flex_shrink_0()
                            .rounded(px(R_CONTROL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, window, cx| {
                                this.close_detail_pane(true, true, Some(window), cx);
                            }))
                            .child(lucide_svg("x", 14.0).text_color(pal.text_secondary)),
                    ),
            )
            .child(flat_divider(pal))
            // 详情滚动主体（末端 16px 专属滚动走廊 + RTL 自动翻转，杜绝贴边裁切）
            .child(
                div()
                    .relative()
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .child(
                        v_flex()
                            .id("todo-detail-scroll-body")
                            .size_full()
                            .overflow_y_scroll()
                            .track_scroll(&self.detail_scroll_handle)
                            .child(
                                v_flex()
                                    .w_full()
                                    .flex_shrink_0()
                                    .pt(px(12.0))
                                    .pb(px(12.0))
                                    .pl(px(if is_rtl() { 16.0 } else { 12.0 }))
                                    .pr(px(if is_rtl() { 12.0 } else { 16.0 }))
                                    .gap(px(10.0))
                    // 0. 顶置未解决异常与待定告警卡（仅存在未解决 Error/Pending 时展示）
                    .children(self.render_detail_unresolved_alerts(task, pal, cx))
                    // 1. 任务主体与强关联子步骤融合主卡（标题 + 紧贴其下的步骤拆解与「+ 添加步骤」）+ 快捷标记
                    .child({
                        let total_steps = task.steps.len();
                        let done_steps = task.steps.iter().filter(|s| s.completed).count();
                        v_flex()
                            .w_full()
                            .flex_shrink_0()
                            .gap(px(8.0))
                            .child(
                                card_box(pal)
                                    // 1a. 多行任务标题（支持 SQL / 分条换行编辑）
                                    .child(
                                        div()
                                            .px(px(10.0))
                                            .py(px(7.0))
                                            .child(
                                                Textarea::new(&self.detail_title_input)
                                                    .appearance(false)
                                                    .xsmall()
                                                    .text_size(fpx(TYPE_SUBHEAD))
                                                    .line_height(lh_subhead_px())
                                                    .font_weight(FontWeight::SEMIBOLD),
                                            ),
                                    )
                                    .child(div().px(px(11.0)).child(flat_divider(pal)))
                                    // 1b. 紧贴任务下方的子步骤列表（强关联呈现，0 步骤时不堆砌多余标题）
                                    .when(total_steps > 0, |box_el| {
                                        box_el.child(
                                            v_flex()
                                                .px(px(11.0))
                                                .pt(px(8.0))
                                                .pb(px(4.0))
                                                .gap(px(4.0))
                                                .child(
                                                    h_dir()
                                                        .items_center()
                                                        .justify_between()
                                                        .pb(px(2.0))
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::SEMIBOLD)
                                                                .text_color(pal.text_muted)
                                                                .text_start_dir()
                                                                .child(i18n::tr_zh("步骤")),
                                                        )
                                                        .child(
                                                            div()
                                                                .flex_shrink_0()
                                                                .px(px(6.0))
                                                                .py(px(1.0))
                                                                .rounded(px(99.0))
                                                                .bg(pal.surface_elevated)
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(if done_steps == total_steps {
                                                                    pal.success
                                                                } else {
                                                                    pal.text_muted
                                                                })
                                                                .child(ltr_isolate(&format!(
                                                                    "{done_steps}/{total_steps}"
                                                                ))),
                                                        ),
                                                )
                                                .children(task.steps.iter().map(|step| {
                                                    let tid_st = task.id.clone();
                                                    let sid_st = step.id.clone();
                                                    let tid_sd = task.id.clone();
                                                    let sid_sd = step.id.clone();
                                                    v_flex()
                                                        .w_full()
                                                        .child(
                                                            h_dir()
                                                                .gap(px(6.0))
                                                                .py(px(3.0))
                                                                .items_center()
                                                                .justify_between()
                                                                .child(
                                                                    h_dir()
                                                                        .id(SharedString::from(format!(
                                                                            "step-{}",
                                                                            step.id
                                                                        )))
                                                                        .flex_1()
                                                                        .min_w_0()
                                                                        .overflow_hidden()
                                                                        .gap(px(8.0))
                                                                        .items_center()
                                                                        .cursor_pointer()
                                                                        .on_click(cx.listener(
                                                                            move |this, _, _, cx| {
                                                                                let _ = this
                                                                                    .store
                                                                                    .toggle_step(
                                                                                        &tid_st, &sid_st,
                                                                                    );
                                                                                cx.notify();
                                                                            },
                                                                        ))
                                                                        .child(
                                                                            div()
                                                                                .size(px(16.0))
                                                                                .flex_shrink_0()
                                                                                .rounded(px(99.0))
                                                                                .border_1()
                                                                                .border_color(
                                                                                    if step.completed {
                                                                                        pal.success
                                                                                    } else {
                                                                                        pal.border_strong
                                                                                    },
                                                                                )
                                                                                .bg(if step.completed {
                                                                                    pal.success
                                                                                } else {
                                                                                    gpui_kit::transparent_black()
                                                                                })
                                                                                .flex()
                                                                                .items_center()
                                                                                .justify_center()
                                                                                .when(
                                                                                    step.completed,
                                                                                    |d| {
                                                                                        d.child(
                                                                                            lucide_svg(
                                                                                                "check",
                                                                                                10.0,
                                                                                            )
                                                                                            .text_color(
                                                                                                pal.on_accent,
                                                                                            ),
                                                                                        )
                                                                                    },
                                                                                ),
                                                                        )
                                                                        .child(
                                                                            div()
                                                                                .flex_1()
                                                                                .min_w_0()
                                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                                                .text_color(
                                                                                    if step.completed {
                                                                                        pal.text_muted
                                                                                    } else {
                                                                                        pal.text_primary
                                                                                    },
                                                                                )
                                                                                .text_start_dir()
                                                                                .when(step.completed, |d| {
                                                                                    d.line_through()
                                                                                })
                                                                                .overflow_x_hidden()
                                                                                .text_ellipsis()
                                                                                .whitespace_nowrap()
                                                                                .child(step.title.clone()),
                                                                        ),
                                                                )
                                                                .child(self.render_step_status_pill(task, step, pal, cx))
                                                                .child(
                                                                    div()
                                                                        .id(SharedString::from(format!(
                                                                            "del-step-{}",
                                                                            step.id
                                                                        )))
                                                                        .size(px(22.0))
                                                                        .rounded(px(4.0))
                                                                        .flex_shrink_0()
                                                                        .flex()
                                                                        .items_center()
                                                                        .justify_center()
                                                                        .cursor_pointer()
                                                                        .hover(|s| s.bg(pal.wash_strong))
                                                                        .on_click(cx.listener(
                                                                            move |this, _, _, cx| {
                                                                                let _ = this
                                                                                    .store
                                                                                    .delete_step(
                                                                                        &tid_sd, &sid_sd,
                                                                                    );
                                                                                cx.notify();
                                                                            },
                                                                        ))
                                                                        .child(
                                                                            lucide_svg("x", 12.0)
                                                                                .text_color(pal.text_muted),
                                                                        ),
                                                                ),
                                                        )
                                                        .children(self.render_step_expanded_ledger(task, step, pal, cx))
                                                })),
                                        )
                                    })
                                    // 1c. 紧贴任务/已有步骤下方的「+ 添加步骤」无缝输入行
                                    .child(
                                        h_dir()
                                            .h(spx(36.0))
                                            .px(spx(11.0))
                                            .gap(spx(7.0))
                                            .items_center()
                                            .hover(|s| s.bg(pal.wash))
                                            .child(
                                                lucide_svg("plus", 14.5)
                                                    .flex_shrink_0()
                                                    .text_color(pal.accent_text),
                                            )
                                            .child(
                                                div().flex_1().min_w_0().h_full().child(
                                                    t3k_input_bare(&self.new_step_input),
                                                ),
                                            ),
                                    )
                                    .child(self.render_ai_breakdown_section(task, pal, cx)),
                            )
                            .child({
                                let myday_lbl = if task.in_my_day {
                                    i18n::tr_zh("已在我的一天")
                                } else {
                                    i18n::tr_zh("加入我的一天")
                                };
                                let star_lbl = if task.important {
                                    i18n::tr_zh("重要")
                                } else {
                                    i18n::tr_zh("标记重要")
                                };
                                let myday_tip = myday_lbl.clone();
                                let star_tip = star_lbl.clone();
                                h_dir()
                                    .w_full()
                                    .gap(px(6.0))
                                    .child(
                                        h_dir()
                                            .id("detail-myday")
                                            .flex_1()
                                            .min_w_0()
                                            .h(crate::typography::spx(BTN_H_STANDARD))
                                            .px(crate::typography::spx(9.0))
                                            .rounded(px(R_CONTROL))
                                            .gap(px(6.0))
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .bg(if task.in_my_day {
                                                hex_alpha(0x2563EB, if pal.dark { 0x24 } else { 0x10 })
                                            } else {
                                                pal.surface_bg
                                            })
                                            .border_1()
                                            .border_color(if task.in_my_day {
                                                hex_alpha(0x2563EB, if pal.dark { 0x55 } else { 0x3D })
                                            } else {
                                                pal.border_subtle
                                            })
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .tooltip(move |w, cx| {
                                                Tooltip::new(myday_tip.clone()).build(w, cx)
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let _ = this.store.toggle_my_day(&tid_myday);
                                                this.reconcile_selected_task_context(Some(window), cx);
                                                cx.notify();
                                            }))
                                            .child(
                                                lucide_svg("sun", 13.5)
                                                    .flex_shrink_0()
                                                    .text_color(if task.in_my_day {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_secondary
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(if task.in_my_day {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_primary
                                                    })
                                                    .overflow_x_hidden()
                                                    .text_ellipsis()
                                                    .whitespace_nowrap()
                                                    .child(myday_lbl),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .id("detail-priority-star")
                                            .min_w_0()
                                            .max_w(px(128.0))
                                            .h(crate::typography::spx(BTN_H_STANDARD))
                                            .px(crate::typography::spx(10.0))
                                            .rounded(px(R_CONTROL))
                                            .gap(px(5.0))
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .bg(if task.important {
                                                hex_alpha(0xD97706, if pal.dark { 0x22 } else { 0x12 })
                                            } else {
                                                pal.surface_bg
                                            })
                                            .border_1()
                                            .border_color(if task.important {
                                                hex_alpha(0xD97706, if pal.dark { 0x55 } else { 0x3D })
                                            } else {
                                                pal.border_subtle
                                            })
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .tooltip(move |w, cx| {
                                                Tooltip::new(star_tip.clone()).build(w, cx)
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                let _ = this.store.toggle_important(&tid_star);
                                                this.reconcile_selected_task_context(Some(window), cx);
                                                cx.notify();
                                            }))
                                            .child(
                                                lucide_svg("star", 13.5)
                                                    .flex_shrink_0()
                                                    .text_color(if task.important {
                                                        pal.warning
                                                    } else {
                                                        pal.text_secondary
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .min_w_0()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(if task.important {
                                                        pal.warning
                                                    } else {
                                                        pal.text_secondary
                                                    })
                                                    .overflow_x_hidden()
                                                    .text_ellipsis()
                                                    .whitespace_nowrap()
                                                    .child(star_lbl),
                                            ),
                                    )
                            })
                    })
                    // 2. 统一日程三行卡片（1:1 复刻截图 1：提醒我 / 添加截止日期 / 重复）
                    .child(
                        card_box(pal)
                            // 2a. 提醒我
                            .child({
                                let is_set = reminder_info.is_some();
                                let is_overdue = !task.completed
                                    && reminder_info.as_ref().is_some_and(|(_, ov)| *ov);
                                let text = reminder_info
                                    .as_ref()
                                    .map(|(lbl, _)| {
                                        if task.completed {
                                            i18n::tr_zh_fmt_str(
                                                "原定提醒：{{time}}",
                                                &[("time", lbl.as_str())],
                                            )
                                        } else {
                                            i18n::tr_zh_fmt_str(
                                                "提醒：{{time}}",
                                                &[("time", lbl.as_str())],
                                            )
                                        }
                                    })
                                    .unwrap_or_else(|| i18n::tr_zh_str("提醒我"));
                                let rem_color = if is_overdue {
                                    pal.danger
                                } else if is_set && task.completed {
                                    pal.text_muted
                                } else if is_set {
                                    pal.accent_text
                                } else {
                                    pal.text_secondary
                                };
                                let active = matches!(self.active_popover, ActivePopover::Reminder);
                                h_dir()
                                    .id("detail-row-reminder")
                                    .h(px(38.0))
                                    .px(px(11.0))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .cursor_pointer()
                                    .bg(if active {
                                        pal.wash_strong
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .hover(|s| s.bg(pal.wash))
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        this.prepare_reminder_editor(&cur_reminder, window, cx);
                                        this.toggle_popover(ActivePopover::Reminder, cx);
                                    }))
                                    .child(
                                        h_dir()
                                            .flex_1()
                                            .gap(px(9.0))
                                            .items_center()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .child(
                                                lucide_svg("alarm-clock", 15.0)
                                                    .flex_shrink_0()
                                                    .text_color(rem_color),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(if is_set && !task.completed {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(rem_color)
                                                    .text_start_dir()
                                                    .overflow_x_hidden()
                                                    .text_ellipsis()
                                                    .whitespace_nowrap()
                                                    .child(text),
                                            ),
                                    )
                                    .when(is_set, |row| {
                                        row.child(
                                            div()
                                                .id("detail-clear-rem")
                                                .size(px(22.0))
                                                .rounded(px(4.0))
                                                .flex_shrink_0()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(pal.wash_strong))
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation();
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    let _ = this.store.set_task_reminder(&tid_clear_rem, "");
                                                    this.status_notice = Some(i18n::tr_zh_str("已清除提醒"));
                                                    cx.notify();
                                                }))
                                                .child(lucide_svg("x", 12.0).text_color(pal.text_muted)),
                                        )
                                    })
                            })
                            .child(div().px(px(11.0)).child(flat_divider(pal)))
                            // 2b. 添加截止日期
                            .child({
                                let is_set = due_urgency != DueUrgency::None;
                                let color = match due_urgency {
                                    DueUrgency::Overdue => pal.danger,
                                    DueUrgency::Today => pal.accent_text,
                                    DueUrgency::Tomorrow => pal.warning,
                                    DueUrgency::Upcoming => pal.accent_text,
                                    DueUrgency::Archived => pal.text_muted,
                                    DueUrgency::None => pal.text_secondary,
                                };
                                let label = if due_urgency == DueUrgency::Archived {
                                    i18n::tr_zh_fmt_str(
                                        "原定截止：{{date}}",
                                        &[("date", due_label.as_str())],
                                    )
                                } else if is_set {
                                    i18n::tr_zh_fmt_str(
                                        "截止：{{date}}",
                                        &[("date", due_label.as_str())],
                                    )
                                } else {
                                    i18n::tr_zh_str("添加截止日期")
                                };
                                let active = matches!(self.active_popover, ActivePopover::DueDate { .. });
                                h_dir()
                                    .id("detail-row-duedate")
                                    .h(px(38.0))
                                    .px(px(11.0))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .cursor_pointer()
                                    .bg(if active {
                                        pal.wash_strong
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .hover(|s| s.bg(pal.wash))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.toggle_popover(
                                            ActivePopover::DueDate {
                                                year: due_open_y,
                                                month: due_open_m,
                                            },
                                            cx,
                                        );
                                    }))
                                    .child(
                                        h_dir()
                                            .flex_1()
                                            .gap(px(9.0))
                                            .items_center()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .child(
                                                lucide_svg("calendar", 15.0)
                                                    .flex_shrink_0()
                                                    .text_color(color),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(
                                                        if is_set
                                                            && due_urgency != DueUrgency::Archived
                                                        {
                                                            FontWeight::SEMIBOLD
                                                        } else {
                                                            FontWeight::MEDIUM
                                                        },
                                                    )
                                                    .text_color(color)
                                                    .text_start_dir()
                                                    .overflow_x_hidden()
                                                    .text_ellipsis()
                                                    .whitespace_nowrap()
                                                    .child(label),
                                            ),
                                    )
                                    .when(is_set, |row| {
                                        row.child(
                                            div()
                                                .id("detail-clear-due")
                                                .size(px(22.0))
                                                .rounded(px(4.0))
                                                .flex_shrink_0()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(pal.wash_strong))
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation();
                                                })
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    cx.stop_propagation();
                                                    let _ = this.store.update_task_details(
                                                        &tid_clear_due,
                                                        None,
                                                        None,
                                                        Some(""),
                                                        None,
                                                    );
                                                    this.reconcile_selected_task_context(
                                                        Some(window),
                                                        cx,
                                                    );
                                                    cx.notify();
                                                }))
                                                .child(lucide_svg("x", 12.0).text_color(pal.text_muted)),
                                        )
                                    })
                            })
                            .child(div().px(px(11.0)).child(flat_divider(pal)))
                            // 2c. 重复周期（含每天/工作日/每周/每月/每年/自定义）
                            .child({
                                let active = matches!(self.active_popover, ActivePopover::Recurrence);
                                let text = if has_recurrence {
                                    i18n::tr_zh_fmt_str(
                                        "重复：{{rule}}",
                                        &[("rule", rec_summary.as_str())],
                                    )
                                } else {
                                    i18n::tr_zh_str("重复")
                                };
                                h_dir()
                                    .id("detail-row-recurrence")
                                    .h(px(38.0))
                                    .px(px(11.0))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(8.0))
                                    .cursor_pointer()
                                    .bg(if active {
                                        pal.wash_strong
                                    } else {
                                        gpui_kit::transparent_black()
                                    })
                                    .hover(|s| s.bg(pal.wash))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.rec_custom_rule = if cur_rec_rule == RecurrenceRule::None {
                                            RecurrenceRule::Weekly
                                        } else {
                                            cur_rec_rule
                                        };
                                        this.rec_custom_interval = cur_rec_interval;
                                        this.rec_custom_weekdays = cur_rec_weekdays.clone();
                                        this.toggle_popover(ActivePopover::Recurrence, cx);
                                    }))
                                    .child(
                                        h_dir()
                                            .flex_1()
                                            .gap(px(9.0))
                                            .items_center()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .child(
                                                lucide_svg("repeat", 15.0)
                                                    .flex_shrink_0()
                                                    .text_color(if has_recurrence {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_secondary
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(if has_recurrence {
                                                        FontWeight::SEMIBOLD
                                                    } else {
                                                        FontWeight::MEDIUM
                                                    })
                                                    .text_color(if has_recurrence {
                                                        pal.accent_text
                                                    } else {
                                                        pal.text_secondary
                                                    })
                                                    .text_start_dir()
                                                    .overflow_x_hidden()
                                                    .text_ellipsis()
                                                    .whitespace_nowrap()
                                                    .child(text),
                                            ),
                                    )
                                    .when(has_recurrence, |row| {
                                        row.child(
                                            div()
                                                .id("detail-clear-rec")
                                                .size(px(22.0))
                                                .rounded(px(4.0))
                                                .flex_shrink_0()
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .hover(|s| s.bg(pal.wash_strong))
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation();
                                                })
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    cx.stop_propagation();
                                                    let _ = this.store.set_task_recurrence(
                                                        &tid_clear_rec,
                                                        RecurrenceRule::None,
                                                        1,
                                                        Vec::new(),
                                                    );
                                                    cx.notify();
                                                }))
                                                .child(lucide_svg("x", 12.0).text_color(pal.text_muted)),
                                        )
                                    })
                            }),
                    )
                    // 3. 跟进人 / 责任人卡片（截图 1「分配给」的离线协作升级方案 A）
                    .child(
                        card_box(pal).child({
                            let active = matches!(self.active_popover, ActivePopover::Assignee);
                            let label = if has_assignee {
                                i18n::tr_zh_fmt_str(
                                    "跟进人：{{name}}",
                                    &[("name", task.assignee.trim())],
                                )
                            } else {
                                i18n::tr_zh_str("分配跟进人")
                            };
                            h_dir()
                                .id("detail-row-assignee")
                                .h(px(38.0))
                                .px(px(11.0))
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .cursor_pointer()
                                .bg(if active {
                                    pal.wash_strong
                                } else {
                                    gpui_kit::transparent_black()
                                })
                                .hover(|s| s.bg(pal.wash))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    let val = cur_assignee.clone();
                                    this.assignee_input
                                        .update(cx, |s, cx| s.set_value(val, window, cx));
                                    this.toggle_popover(ActivePopover::Assignee, cx);
                                }))
                                .child(
                                    h_dir()
                                        .flex_1()
                                        .gap(px(9.0))
                                        .items_center()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .child(
                                            lucide_svg(
                                                if has_assignee { "user-check" } else { "user-plus" },
                                                15.0,
                                            )
                                            .flex_shrink_0()
                                            .text_color(if has_assignee {
                                                pal.accent_text
                                            } else {
                                                pal.text_secondary
                                            }),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(if has_assignee {
                                                    FontWeight::SEMIBOLD
                                                } else {
                                                    FontWeight::MEDIUM
                                                })
                                                .text_color(if has_assignee {
                                                    pal.accent_text
                                                } else {
                                                    pal.text_secondary
                                                })
                                                .text_start_dir()
                                                .overflow_x_hidden()
                                                .text_ellipsis()
                                                .whitespace_nowrap()
                                                .child(label),
                                        ),
                                )
                                .when(has_assignee, |row| {
                                    row.child(
                                        div()
                                            .id("detail-clear-assignee")
                                            .size(px(22.0))
                                            .rounded(px(4.0))
                                            .flex_shrink_0()
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                cx.stop_propagation();
                                            })
                                            .on_click(cx.listener(move |this, _, window, cx| {
                                                cx.stop_propagation();
                                                let _ = this.store.set_task_assignee(&tid_clear_assignee, "");
                                                this.reconcile_selected_task_context(
                                                    Some(window),
                                                    cx,
                                                );
                                                cx.notify();
                                            }))
                                            .child(lucide_svg("x", 12.0).text_color(pal.text_muted)),
                                    )
                                })
                        }),
                    )
                    // 4. 添加文件与附件卡片（截图 1「添加文件」：方案 A 本地路径引用 + 剪贴板截图托管副本 + 拖拽直挂）
                    .child(
                        card_box(pal)
                            .child(
                                h_dir()
                                    .h(px(38.0))
                                    .px(px(11.0))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .child(
                                        h_dir()
                                            .id("detail-add-file")
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .h_full()
                                            .gap(px(9.0))
                                            .items_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.trigger_browse_attachment_files(&tid_browse_att, cx);
                                            }))
                                            .child(
                                                lucide_svg("paperclip", 15.0)
                                                    .flex_shrink_0()
                                                    .text_color(pal.text_secondary),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .text_start_dir()
                                                    .overflow_x_hidden()
                                                    .text_ellipsis()
                                                    .whitespace_nowrap()
                                                    .child(if task.attachments.is_empty() {
                                                        i18n::tr_zh("添加文件（支持拖拽）")
                                                    } else {
                                                        let count = task.attachments.len().to_string();
                                                        i18n::tr_zh_fmt(
                                                            "添加文件 · 已挂 {{count}} 个",
                                                            &[("count", &count)],
                                                        )
                                                    }),
                                            ),
                                    )
                                    .child(
                                        h_dir()
                                            .id("detail-paste-clip-att")
                                            .flex_shrink_0()
                                            .px(px(7.0))
                                            .h(px(24.0))
                                            .rounded(px(5.0))
                                            .bg(pal.surface_elevated)
                                            .border_1()
                                            .border_color(pal.border_hairline)
                                            .items_center()
                                            .gap(px(4.0))
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong))
                                            .tooltip(|w, cx| {
                                                Tooltip::new(i18n::tr_zh(
                                                    "粘贴剪贴板截图（自动托管防丢）或已复制文件 (Ctrl+V)",
                                                ))
                                                .build(w, cx)
                                            })
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.trigger_paste_clipboard_attachment(&tid_paste_att, cx);
                                            }))
                                            .child(
                                                lucide_svg("image", 11.5)
                                                    .flex_shrink_0()
                                                    .text_color(pal.text_secondary),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh("贴图")),
                                            ),
                                    ),
                            )
                            .when(!task.attachments.is_empty(), |box_el| {
                                box_el.child(flat_divider(pal)).child(
                                    v_flex()
                                        .p(px(8.0))
                                        .gap(px(6.0))
                                        .children(task.attachments.iter().map(|att| {
                                            self.render_attachment_row(&task.id, att, pal, cx)
                                        })),
                                )
                            }),
                    )
                    // 5. 多行备注编辑 + 底部精确「更新日期 + 星期 + 时间」脚注
                    .child({
                        let effective_updated_ms = if task.updated_at > 0 {
                            task.updated_at
                        } else {
                            task.created_at
                        };
                        let updated_label = format_task_timestamp_zh(effective_updated_ms)
                            .map(|s| i18n::tr_zh_fmt_str("已在 {{time}} 更新", &[("time", &s)]));
                        let updated_tip = format_task_timestamp_full_zh(effective_updated_ms)
                            .map(|s| i18n::tr_zh_fmt_str("最近更新时间：{{time}}", &[("time", &s)]));
                        v_flex()
                            .w_full()
                            .flex_shrink_0()
                            .p(px(11.0))
                            .rounded(px(R_CARD))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_subtle)
                            .gap(px(6.0))
                            .items_start_dir()
                            .child(
                                div()
                                    .w_full()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_muted)
                                    .text_start_dir()
                                    .child(i18n::tr_zh("备注")),
                            )
                            .child(div().w_full().child(t3k_textarea(&self.detail_note_input)))
                            .when_some(updated_label, |col, lbl| {
                                col.child(div().w_full().pt(px(3.0)).child(flat_divider(pal))).child(
                                    h_dir()
                                        .id("detail-updated-timestamp")
                                        .w_full()
                                        .pt(px(2.0))
                                        .gap(px(5.5))
                                        .items_center()
                                        .when_some(updated_tip, |el, tip| {
                                            el.tooltip(move |w, cx| {
                                                Tooltip::new(tip.clone()).build(w, cx)
                                            })
                                        })
                                        .child(
                                            lucide_svg("clock", 11.5)
                                                .flex_shrink_0()
                                                .text_color(pal.text_muted),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_muted)
                                                .text_start_dir()
                                                .overflow_x_hidden()
                                                .text_ellipsis()
                                                .whitespace_nowrap()
                                                .child(lbl),
                                        ),
                                )
                            })
                    })
                    // 6. 人机协同「来龙去脉与记账本」时间线卡片
                    .child(self.render_detail_ledger_card(task, pal, cx)),
                            ),
                )
                .child(
                    div().absolute().inset_0().child(
                        Scrollbar::vertical(&self.detail_scroll_handle)
                            .id("todo-detail-scrollbar")
                            .placement(if is_rtl() {
                                ScrollbarPlacement::BottomLeft
                            } else {
                                ScrollbarPlacement::BottomRight
                            })
                            .viewport_from_layout(),
                    ),
                ),
            )
            // 精致固定底栏（始终完整呈现「创建日期 + 星期几 + 精确时间」与「更新日期 + 星期几 + 精确时间」+ 安全删除图标按钮）
            .child(flat_divider(pal))
            .child({
                let effective_updated_ms = if task.updated_at > 0 {
                    task.updated_at
                } else {
                    task.created_at
                };
                let created_str = format_task_timestamp_zh(task.created_at)
                    .map(|s| i18n::tr_zh_fmt_str("创建于 {{time}}", &[("time", &s)]));
                let updated_str = format_task_timestamp_zh(effective_updated_ms)
                    .map(|s| i18n::tr_zh_fmt_str("更新于 {{time}}", &[("time", &s)]));
                let completed_str = if task.completed {
                    task.completed_at
                        .and_then(format_task_timestamp_zh)
                        .map(|s| i18n::tr_zh_fmt_str("完成于 {{time}}", &[("time", &s)]))
                } else {
                    None
                };
                let mut tip_parts: Vec<String> = Vec::new();
                if let Some(c) = format_task_timestamp_full_zh(task.created_at) {
                    tip_parts.push(i18n::tr_zh_fmt_str("创建于 {{time}}", &[("time", &c)]));
                }
                if let Some(u) = format_task_timestamp_full_zh(effective_updated_ms) {
                    tip_parts.push(i18n::tr_zh_fmt_str("更新于 {{time}}", &[("time", &u)]));
                }
                if task.completed {
                    if let Some(d) = task.completed_at.and_then(format_task_timestamp_full_zh) {
                        tip_parts.push(i18n::tr_zh_fmt_str("完成于 {{time}}", &[("time", &d)]));
                    }
                }
                let footer_tip = if tip_parts.is_empty() {
                    None
                } else {
                    Some(tip_parts.join(" · "))
                };
                let primary_label = created_str.unwrap_or_else(|| i18n::tr_zh_str("已同步至本地 WAL"));
                let secondary_label = completed_str.or(updated_str);

                h_dir()
                    .min_h(px(48.0))
                    .px(px(14.0))
                    .py(px(7.0))
                    .flex_shrink_0()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        v_flex()
                            .id("detail-footer-timestamp")
                            .flex_1()
                            .min_w_0()
                            .items_start_dir()
                            .gap(px(2.0))
                            .when_some(footer_tip, |el, tip| {
                                el.tooltip(move |w, cx| Tooltip::new(tip.clone()).build(w, cx))
                            })
                            .child(
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .text_start_dir()
                                    .overflow_x_hidden()
                                    .text_ellipsis()
                                    .whitespace_nowrap()
                                    .child(primary_label),
                            )
                            .when_some(secondary_label, |col, sub_lbl| {
                                col.child(
                                    div()
                                        .w_full()
                                        .min_w_0()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .text_color(pal.text_muted)
                                        .text_start_dir()
                                        .overflow_x_hidden()
                                        .text_ellipsis()
                                        .whitespace_nowrap()
                                        .child(sub_lbl),
                                )
                            }),
                    )
                    .child(
                        div()
                            .id("delete-task")
                            .size(px(28.0))
                            .flex_shrink_0()
                            .rounded(px(R_CONTROL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| {
                                s.bg(hex_alpha(0xE11D48, if pal.dark { 0x26 } else { 0x12 }))
                            })
                            .tooltip(|w, cx| {
                                Tooltip::new(i18n::tr_zh("删除此任务 (Delete)")).build(w, cx)
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let _ = this.store.delete_task(&tid_del);
                                this.close_detail_pane(false, true, Some(window), cx);
                                this.status_notice = Some(i18n::tr_zh_str("已删除任务"));
                                this.release_input_focus(window, cx);
                            }))
                            .child(lucide_svg("trash-2", 14.5).text_color(pal.text_secondary)),
                    )
            })
    }

    fn render_attachment_row(
        &self,
        task_id: &str,
        att: &TodoAttachment,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let tid_rm = task_id.to_string();
        let aid_rm = att.id.clone();
        let open_path = att.path.clone();
        let reveal_path = att.path.clone();
        let exists = att.exists_locally();
        let is_img = att.is_image();
        let meta_label = if !att.path.trim().is_empty() {
            let tag = if !exists {
                i18n::tr_zh_str("文件已移动")
            } else if att.is_managed_copy {
                i18n::tr_zh_str("托管截图")
            } else {
                i18n::tr_zh_str("本地引用")
            };
            if att.size_bytes > 0 {
                let sz = format_file_size(att.size_bytes);
                i18n::tr_zh_fmt_str("{{tag}} · {{size}}", &[("tag", &tag), ("size", &sz)])
            } else {
                tag
            }
        } else {
            i18n::tr_zh_str("云端导入记录（无本地副本）")
        };

        h_dir()
            .id(SharedString::from(format!("att-row-{}", att.id)))
            .w_full()
            .p(px(6.0))
            .rounded(px(R_CONTROL))
            .bg(pal.surface_elevated)
            .border_1()
            .border_color(pal.border_hairline)
            .gap(px(8.0))
            .items_center()
            .when(exists, |el| el.cursor_pointer().hover(|s| s.bg(pal.wash_strong)))
            .on_click(cx.listener(move |this, _, _, cx| {
                if !open_path.trim().is_empty() {
                    this.open_attachment_path(&open_path, cx);
                }
            }))
            // 逻辑起始缩略图或文件类型微徽标
            .child(if exists && is_img {
                div()
                    .size(px(32.0))
                    .rounded(px(5.0))
                    .overflow_hidden()
                    .flex_shrink_0()
                    .border_1()
                    .border_color(pal.border_hairline)
                    .child(
                        img(PathBuf::from(&att.path))
                            .size_full()
                            .object_fit(ObjectFit::Cover),
                    )
                    .into_any_element()
            } else {
                div()
                    .size(px(32.0))
                    .rounded(px(5.0))
                    .bg(pal.surface_bg)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(
                        lucide_svg(if is_img { "image" } else { "file" }, 14.5)
                            .text_color(pal.text_secondary),
                    )
                    .into_any_element()
            })
            // 中间文件名 + 状态元数据
            .child(
                v_flex()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .items_start_dir()
                    .gap(px(1.5))
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_primary)
                            .text_start_dir()
                            .overflow_x_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(ltr_isolate(&att.name)),
                    )
                    .child(
                        div()
                            .w_full()
                            .min_w_0()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .text_color(if !att.path.is_empty() && !exists {
                                pal.danger
                            } else {
                                pal.text_muted
                            })
                            .text_start_dir()
                            .overflow_x_hidden()
                            .text_ellipsis()
                            .whitespace_nowrap()
                            .child(meta_label),
                    ),
            )
            // 逻辑末端操作：在文件管理器中定位 + 移除
            .when(exists, |row| {
                row.child(
                    div()
                        .id(SharedString::from(format!("att-reveal-{}", att.id)))
                        .size(px(22.0))
                        .rounded(px(4.0))
                        .flex_shrink_0()
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .hover(|s| s.bg(pal.wash_strong))
                        .tooltip(|w, cx| Tooltip::new(i18n::tr_zh("在文件管理器中定位")).build(w, cx))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                            cx.stop_propagation();
                        })
                        .on_click(cx.listener(move |this, _, _, cx| {
                            cx.stop_propagation();
                            this.reveal_attachment_path(&reveal_path, cx);
                        }))
                        .child(lucide_svg("folder-open", 12.5).text_color(pal.text_secondary)),
                )
            })
            .child(
                div()
                    .id(SharedString::from(format!("att-rm-{}", att.id)))
                    .size(px(22.0))
                    .rounded(px(4.0))
                    .flex_shrink_0()
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(pal.wash_strong))
                    .tooltip(|w, cx| Tooltip::new(i18n::tr_zh("移除附件")).build(w, cx))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                        cx.stop_propagation();
                    })
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        let _ = this.store.remove_attachment(&tid_rm, &aid_rm);
                        this.status_notice = Some(i18n::tr_zh_str("已移除附件"));
                        cx.notify();
                    }))
                    .child(lucide_svg("x", 12.0).text_color(pal.text_muted)),
            )
    }

    pub(super) fn resolve_list_display_name(&self, list_id: &str) -> String {
        if list_id.is_empty() || list_id == LIST_TASKS {
            return i18n::tr_zh_str("收集箱");
        }
        self.store
            .database()
            .lists
            .iter()
            .find(|l| l.id == list_id)
            .map(|l| l.name.clone())
            .unwrap_or_else(|| i18n::tr_zh_str("收集箱"))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn task_timestamp_format_includes_date_weekday_and_time() {
        assert_eq!(format_task_timestamp_zh(0), None);
        assert_eq!(format_task_timestamp_zh(-1), None);
        // 2025-06-20 14:35:12 (Local)
        let dt = Local.with_ymd_and_hms(2025, 6, 20, 14, 35, 12).single().unwrap();
        let ms = dt.timestamp_millis();
        let short = format_task_timestamp_zh(ms).expect("formatted short timestamp");
        let full = format_task_timestamp_full_zh(ms).expect("formatted full timestamp");
        assert!(short.contains("2025") && short.contains("14:35"));
        assert!(full.contains("2025") && full.contains("14:35:12"));
        if i18n::locale_code() == "zh" {
            assert_eq!(short, "2025年6月20日 周五 14:35");
            assert_eq!(full, "2025年6月20日 周五 14:35:12");
        }
    }

    #[test]
    fn default_next_reminder_dt_allows_late_night_and_rolls_over_midnight() {
        // 晚间 21:30 -> 22:30（彻底解除旧版 21:00 硬上限）
        let t1 = Local.with_ymd_and_hms(2026, 12, 17, 21, 30, 0).single().unwrap();
        assert_eq!(
            default_next_reminder_dt(t1),
            (NaiveDate::from_ymd_opt(2026, 12, 17).unwrap(), 22, 30)
        );

        // 加班 22:15 -> 23:15
        let t2 = Local.with_ymd_and_hms(2026, 12, 17, 22, 15, 0).single().unwrap();
        assert_eq!(
            default_next_reminder_dt(t2),
            (NaiveDate::from_ymd_opt(2026, 12, 17).unwrap(), 23, 15)
        );

        // 深夜 23:20 -> 次日 00:20（跨午夜自动进位）
        let t3 = Local.with_ymd_and_hms(2026, 12, 17, 23, 20, 0).single().unwrap();
        assert_eq!(
            default_next_reminder_dt(t3),
            (NaiveDate::from_ymd_opt(2026, 12, 18).unwrap(), 0, 20)
        );

        // 跨年 2026-12-31 23:45 -> 2027-01-01 00:45
        let t4 = Local.with_ymd_and_hms(2026, 12, 31, 23, 45, 0).single().unwrap();
        assert_eq!(
            default_next_reminder_dt(t4),
            (NaiveDate::from_ymd_opt(2027, 1, 1).unwrap(), 0, 45)
        );
    }

    #[test]
    fn parse_custom_time_hhmm_parses_standard_late_night_compact_and_rejects_invalid() {
        assert_eq!(parse_custom_time_hhmm("21:30"), Some((21, 30)));
        assert_eq!(parse_custom_time_hhmm("22:30"), Some((22, 30)));
        assert_eq!(parse_custom_time_hhmm("23:45"), Some((23, 45)));
        assert_eq!(parse_custom_time_hhmm("23:55"), Some((23, 55)));
        assert_eq!(parse_custom_time_hhmm("00:15"), Some((0, 15)));
        assert_eq!(parse_custom_time_hhmm("9:05"), Some((9, 5)));
        assert_eq!(parse_custom_time_hhmm(" 22：30 "), Some((22, 30)));
        assert_eq!(parse_custom_time_hhmm("２３：４５"), Some((23, 45)));
        assert_eq!(parse_custom_time_hhmm("22.30"), Some((22, 30)));
        assert_eq!(parse_custom_time_hhmm("2230"), Some((22, 30)));
        assert_eq!(parse_custom_time_hhmm("0015"), Some((0, 15)));
        assert_eq!(parse_custom_time_hhmm("2359"), Some((23, 59)));
        assert_eq!(parse_custom_time_hhmm("930"), Some((9, 30)));

        // 非法边界全部拒收
        assert_eq!(parse_custom_time_hhmm(""), None);
        assert_eq!(parse_custom_time_hhmm("   "), None);
        assert_eq!(parse_custom_time_hhmm("24:00"), None);
        assert_eq!(parse_custom_time_hhmm("25:10"), None);
        assert_eq!(parse_custom_time_hhmm("12:60"), None);
        assert_eq!(parse_custom_time_hhmm("2360"), None);
        assert_eq!(parse_custom_time_hhmm("2400"), None);
        assert_eq!(parse_custom_time_hhmm("-1:30"), None);
        assert_eq!(parse_custom_time_hhmm("ab:cd"), None);
        assert_eq!(parse_custom_time_hhmm("12:30:00"), None);
        assert_eq!(parse_custom_time_hhmm("22"), None);
        assert_eq!(parse_custom_time_hhmm("12345"), None);
    }

    #[test]
    fn parse_custom_date_ymd_parses_flexible_formats_and_rejects_invalid_dates() {
        assert_eq!(
            parse_custom_date_ymd("2026-12-18"),
            NaiveDate::from_ymd_opt(2026, 12, 18)
        );
        assert_eq!(
            parse_custom_date_ymd("2026/12/8"),
            NaiveDate::from_ymd_opt(2026, 12, 8)
        );
        assert_eq!(
            parse_custom_date_ymd("2026.01.05"),
            NaiveDate::from_ymd_opt(2026, 1, 5)
        );
        assert_eq!(
            parse_custom_date_ymd("20261231"),
            NaiveDate::from_ymd_opt(2026, 12, 31)
        );
        assert_eq!(
            parse_custom_date_ymd("２０２６－１２－１８"),
            NaiveDate::from_ymd_opt(2026, 12, 18)
        );
        // 非法公历日期拒收
        assert_eq!(parse_custom_date_ymd("2026-02-30"), None);
        assert_eq!(parse_custom_date_ymd("2026-13-01"), None);
        assert_eq!(parse_custom_date_ymd(""), None);
        assert_eq!(parse_custom_date_ymd("tomorrow"), None);
    }

    #[test]
    fn todo_escape_state_machine_releases_input_focus_before_closing_detail_pane() {
        // 1. 输入框获焦 + 详情面板已打开 -> 第一下 Esc 仅退出输入态，绝不直接关闭详情
        assert_eq!(
            resolve_todo_escape_action(false, false, false, true, false, false, true),
            TodoEscapeAction::ReleaseInputFocusOnly
        );
        // 2. 释放焦点后再次按 Esc -> 收起详情面板
        assert_eq!(
            resolve_todo_escape_action(false, false, false, false, false, false, true),
            TodoEscapeAction::CloseDetailPane
        );
        // 3. 弹出层（如提醒时间编辑）优先级高于普通输入框释放
        assert_eq!(
            resolve_todo_escape_action(true, false, false, true, false, false, true),
            TodoEscapeAction::ClosePopoverAndReleaseFocus
        );
        // 4. 正在重命名清单/分组时优先取消重命名并释放焦点
        assert_eq!(
            resolve_todo_escape_action(false, true, false, true, false, false, true),
            TodoEscapeAction::CancelRenameListAndReleaseFocus
        );
        assert_eq!(
            resolve_todo_escape_action(false, false, true, true, false, false, false),
            TodoEscapeAction::CancelRenameGroupAndReleaseFocus
        );
        // 5. 抽屉与导入面板先于详情面板收起；全空时返回 None
        assert_eq!(
            resolve_todo_escape_action(false, false, false, false, true, true, true),
            TodoEscapeAction::CloseSidebarDrawer
        );
        assert_eq!(
            resolve_todo_escape_action(false, false, false, false, false, true, true),
            TodoEscapeAction::CloseImportPanel
        );
        assert_eq!(
            resolve_todo_escape_action(false, false, false, false, false, false, false),
            TodoEscapeAction::None
        );
    }

    #[test]
    fn describe_due_date_i18n_includes_weekday_and_exact_overdue_days() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        let (lbl_over, urg_over) = describe_due_date_i18n("2026-12-22", today, false);
        assert_eq!(urg_over, DueUrgency::Overdue);
        assert!(lbl_over.contains("3") && lbl_over.contains("12-22"));

        let (lbl_today, urg_today) = describe_due_date_i18n("2026-12-25", today, false);
        assert_eq!(urg_today, DueUrgency::Today);
        assert!(!lbl_today.is_empty());

        let (lbl_tom, urg_tom) = describe_due_date_i18n("2026-12-26", today, false);
        assert_eq!(urg_tom, DueUrgency::Tomorrow);
        assert!(!lbl_tom.is_empty());

        // 7 天内（2026-12-27 周日）与 7 天后跨年（2027-01-15 周五）均带星期几
        let (lbl_week, urg_week) = describe_due_date_i18n("2026-12-27", today, false);
        assert_eq!(urg_week, DueUrgency::Upcoming);
        assert!(lbl_week.contains("12-27"));
        if i18n::locale_code() == "zh" {
            assert!(lbl_week.contains("周日"));
        }

        let (lbl_far, urg_far) = describe_due_date_i18n("2027-01-15", today, false);
        assert_eq!(urg_far, DueUrgency::Upcoming);
        assert!(lbl_far.contains("2027-01-15"));
        if i18n::locale_code() == "zh" {
            assert!(lbl_far.contains("周五"));
        }

        let (_, urg_done) = describe_due_date_i18n("2026-12-22", today, true);
        assert_eq!(urg_done, DueUrgency::Archived);
    }
}
