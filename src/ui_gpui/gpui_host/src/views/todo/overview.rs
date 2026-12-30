// ─────────────────────────────────────────────────────────────────────────────
// todo/overview.rs — 双层融合待办汇总驾驶舱与跨清单智能视图增强模块
//
// 架构职责（严格高内聚、零侵入、纯函数可测）：
//   1. 顶层领域聚合引擎：MECE 5 段到期时间轴闭合分桶（已逾期 / 今天 / 明天 / 一周内 / 未来）
//      + 无排期久置 (>14 天未更新) 嗅探 + 已完成时间窗（本周 / 本月 / 全部）切片；
//   2. 第一层智能视图补强：
//      - 跨清单三要素微胶囊（所属清单来源 + 子步骤进度 + 增强到期日色阶 + 行尾一键我的一天）；
//      - 「已计划 (`LIST_PLANNED`)」完整 5 段 MECE 可折叠时间轴渲染；
//      - 「全部任务 (`LIST_ALL`)」有排期/重要优先 + 按客户清单折叠分组与平铺双态切换；
//      - 「我的一天 (`LIST_MY_DAY`)」空态直达待办汇总挑选今日任务的闭环引导；
//   3. 第二层全新原生「待办汇总 (`LIST_OVERVIEW`)」世界级驾驶舱：
//      - 顶栏克制入口按钮（含逾期静默提示点 + 再次点击 / Esc 丝滑返回原视图）；
//      - 顶部「左 4 全局态势 | 右 5 完整 MECE 时间轴 + 可点击『已计划 · N』组头」双区 Bento 卡片；
//      - 下方联动筛选工具条 + 多维手风琴分组（按清单 / 按时间 / 按状态）+ 沉睡清零清单收敛条；
//      - 100% 复用 `render_task_row` 原位勾选、星标、我的一天、右键菜单与右侧详情抽屉。
// ─────────────────────────────────────────────────────────────────────────────

use std::cmp::Ordering;
use std::collections::{HashMap, HashSet};

use chrono::{Datelike, Duration, Local, NaiveDate, TimeZone};
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::v_flex;
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, rgba, Context, FontWeight, Hsla, InteractiveElement as _, IntoElement, MouseButton,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _, Window,
};
use tools3000_todo_engine::{
    now_unix_ms, task_needs_attention, unresolved_error_count, unresolved_pending_count,
    DueUrgency, TodoList, TodoTask, WorkState, LIST_ALL, LIST_ASSIGNED, LIST_ATTENTION,
    LIST_COMPLETED, LIST_IMPORTANT, LIST_MY_DAY, LIST_PLANNED, LIST_TASKS,
};

use crate::assets_icons::lucide_svg;
use crate::i18n::{self, h_dir, icon_chevron_forward, RtlStyledExt};
use crate::theme_bridge::{calibrated_rgb as rgb, hex_alpha, GpuiPalette};
use crate::typography::{TypographyExt as _, TYPE_BODY, TYPE_CAPTION, TYPE_DISPLAY, TYPE_SUBHEAD};
use crate::ui_primitives::{
    card_shadows, fpx, pill_shadows, scale_dim, spx, titlebar_clickable, BTN_H_COMPACT, R_CARD,
    R_CONTROL,
};

use super::theme::ResolvedListTheme;
use super::{TodoAppView, COMPLETED_PAGE_STEP, TASK_CARD_RADIUS};

/// 待办汇总驾驶舱内置视图标识（严禁与任何自定义清单 ID 碰撞）
pub const LIST_OVERVIEW: &str = "overview";
/// 无排期任务判定为「久未更新」的天数阈值（14 天）
pub const STALE_NO_DUE_DAYS: i64 = 14;
const MS_PER_DAY: i64 = 86_400_000;

/// 完整 MECE 到期日时间桶（严格互斥且完备覆盖所有未完成任务）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum DueTimeBucket {
    Overdue,
    Today,
    Tomorrow,
    Within7Days,
    Future,
    NoDue,
}

impl DueTimeBucket {
    pub const PLANNED_ORDER: [Self; 5] = [
        Self::Overdue,
        Self::Today,
        Self::Tomorrow,
        Self::Within7Days,
        Self::Future,
    ];

    pub fn sort_rank(self) -> u8 {
        match self {
            Self::Overdue => 0,
            Self::Today => 1,
            Self::Tomorrow => 2,
            Self::Within7Days => 3,
            Self::Future => 4,
            Self::NoDue => 5,
        }
    }

    pub fn key(self) -> &'static str {
        match self {
            Self::Overdue => "overdue",
            Self::Today => "today",
            Self::Tomorrow => "tomorrow",
            Self::Within7Days => "within_7d",
            Self::Future => "future",
            Self::NoDue => "no_due",
        }
    }

    pub fn accent_hex(self, pal: GpuiPalette) -> u32 {
        match self {
            Self::Overdue => 0xE11D48,
            Self::Today => pal.accent_hex,
            Self::Tomorrow => 0x0284C7,
            Self::Within7Days => 0x16A34A,
            Self::Future => 0x7C3AED,
            Self::NoDue => 0xEA580C,
        }
    }

    pub fn timeline_label(self) -> SharedString {
        match self {
            Self::Overdue => i18n::tr_zh("先前已逾期"),
            Self::Today => i18n::tr_zh("今天"),
            Self::Tomorrow => i18n::tr_zh("明天"),
            Self::Within7Days => i18n::tr_zh("一周内"),
            Self::Future => i18n::tr_zh("未来"),
            Self::NoDue => i18n::tr_zh("无排期"),
        }
    }
}

/// 汇总驾驶舱顶部可点击指标卡片标识
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum OverviewFilterCard {
    #[default]
    AllActive,
    InProgressOrAttention,
    NoDue,
    Completed,
    PlannedAll,
    Overdue,
    Today,
    Tomorrow,
    Within7Days,
    Future,
}

impl OverviewFilterCard {
    pub fn default_group_by(self) -> OverviewGroupBy {
        match self {
            Self::PlannedAll | Self::Completed => OverviewGroupBy::ByTime,
            _ => OverviewGroupBy::ByList,
        }
    }

    pub fn label(self) -> SharedString {
        match self {
            Self::AllActive => i18n::tr_zh("全部待办"),
            Self::InProgressOrAttention => i18n::tr_zh("进行中 / 关注"),
            Self::NoDue => i18n::tr_zh("无排期待办"),
            Self::Completed => i18n::tr_zh("已完成"),
            Self::PlannedAll => i18n::tr_zh("已计划"),
            Self::Overdue => i18n::tr_zh("已逾期"),
            Self::Today => i18n::tr_zh("今天"),
            Self::Tomorrow => i18n::tr_zh("明天"),
            Self::Within7Days => i18n::tr_zh("一周内"),
            Self::Future => i18n::tr_zh("未来"),
        }
    }
}

/// 汇总驾驶舱下方任务列表的分组视角
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
#[allow(clippy::enum_variant_names)]
pub enum OverviewGroupBy {
    #[default]
    ByList,
    ByTime,
    ByWorkState,
}

/// 「已完成」卡片与复盘列表的时间范围切片
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum CompletedRange {
    #[default]
    ThisWeek,
    ThisMonth,
    All,
}

impl CompletedRange {
    pub fn label(self) -> SharedString {
        match self {
            Self::ThisWeek => i18n::tr_zh("本周"),
            Self::ThisMonth => i18n::tr_zh("本月"),
            Self::All => i18n::tr_zh("全部"),
        }
    }
}

/// 已完成任务按完成日期分组的时间桶
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum CompletedDateBucket {
    Today,
    Yesterday,
    ThisWeek,
    ThisMonth,
    Earlier,
}

impl CompletedDateBucket {
    pub const ORDER: [Self; 5] = [
        Self::Today,
        Self::Yesterday,
        Self::ThisWeek,
        Self::ThisMonth,
        Self::Earlier,
    ];

    pub fn key(self) -> &'static str {
        match self {
            Self::Today => "done_today",
            Self::Yesterday => "done_yesterday",
            Self::ThisWeek => "done_this_week",
            Self::ThisMonth => "done_this_month",
            Self::Earlier => "done_earlier",
        }
    }

    pub fn accent_hex(self, pal: GpuiPalette) -> u32 {
        match self {
            Self::Today => pal.accent_hex,
            Self::Yesterday => 0x0D9488,
            Self::ThisWeek => 0x16A34A,
            Self::ThisMonth => 0x0284C7,
            Self::Earlier => 0x64748B,
        }
    }

    pub fn label(self) -> SharedString {
        match self {
            Self::Today => i18n::tr_zh("今天"),
            Self::Yesterday => i18n::tr_zh("昨天"),
            Self::ThisWeek => i18n::tr_zh("本周"),
            Self::ThisMonth => i18n::tr_zh("本月"),
            Self::Earlier => i18n::tr_zh("更早"),
        }
    }
}

/// 「全部任务 (`LIST_ALL`)」视图排布模式（默认按客户清单折叠分组，支持一键切换平铺）
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash, Default)]
pub enum AllViewMode {
    #[default]
    Grouped,
    Flat,
}

/// 汇总驾驶舱与跨清单智能视图的会话级 UI 交互状态
#[derive(Debug, Clone)]
pub struct TodoOverviewState {
    pub return_view: String,
    pub active_card: OverviewFilterCard,
    pub group_by: OverviewGroupBy,
    pub completed_range: CompletedRange,
    pub no_due_stale_only: bool,
    pub overview_collapsed: HashSet<String>,
    pub show_cleared_lists: bool,
    pub planned_collapsed: HashSet<String>,
    pub all_view_mode: AllViewMode,
    pub all_collapsed: HashSet<String>,
}

impl Default for TodoOverviewState {
    fn default() -> Self {
        Self {
            return_view: LIST_MY_DAY.to_string(),
            active_card: OverviewFilterCard::AllActive,
            group_by: OverviewGroupBy::ByList,
            completed_range: CompletedRange::ThisWeek,
            no_due_stale_only: false,
            overview_collapsed: HashSet::new(),
            show_cleared_lists: false,
            planned_collapsed: HashSet::new(),
            all_view_mode: AllViewMode::Grouped,
            all_collapsed: HashSet::new(),
        }
    }
}

impl TodoOverviewState {
    pub fn select_card(&mut self, card: OverviewFilterCard) {
        self.active_card = card;
        self.group_by = card.default_group_by();
        if card != OverviewFilterCard::NoDue {
            self.no_due_stale_only = false;
        }
    }
}

/// 汇总驾驶舱核心指标快照（严格满足 MECE 数学闭合不变式）
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct OverviewMetrics {
    pub all_active: usize,
    pub in_progress_or_attention: usize,
    pub no_due: usize,
    pub stale_no_due: usize,
    pub completed_in_range: usize,
    pub completed_total: usize,
    pub planned: usize,
    pub overdue: usize,
    pub today: usize,
    pub tomorrow: usize,
    pub within_7d: usize,
    pub future: usize,
}

#[derive(Debug, Clone)]
pub struct TaskAccordionGroup {
    pub key: String,
    pub title: String,
    pub dot_hex: u32,
    pub target_list_id: Option<String>,
    pub overdue_count: usize,
    pub tasks: Vec<TodoTask>,
}

#[derive(Debug, Clone, PartialEq, Eq)]
pub struct ClearedListSummary {
    pub id: String,
    pub name: String,
    pub dot_hex: u32,
}

#[derive(Debug, Clone, Copy)]
struct BentoCardSpec {
    id: &'static str,
    card: OverviewFilterCard,
    count: usize,
    icon: &'static str,
    strip_hex: u32,
    stale_badge: Option<usize>,
    is_overdue_card: bool,
}

impl BentoCardSpec {
    const fn new(
        id: &'static str,
        card: OverviewFilterCard,
        count: usize,
        icon: &'static str,
        strip_hex: u32,
    ) -> Self {
        Self { id, card, count, icon, strip_hex, stale_badge: None, is_overdue_card: false }
    }
    const fn with_stale(mut self, stale: usize) -> Self {
        self.stale_badge = Some(stale);
        self
    }
    const fn overdue(mut self) -> Self {
        self.is_overdue_card = true;
        self
    }
}

#[derive(Debug, Clone, Copy)]
enum AccordionToggleScope {
    Overview,
    Planned,
    AllGrouped,
}

// ─────────────────────────────────────────────────────────────────────────────
// 纯函数聚合与分类算法（100% 脱离 GPUI 上下文，全面可单测）
// ─────────────────────────────────────────────────────────────────────────────

/// 判定当前是否处于跨清单智能视图（或全局搜索态）——决定是否展示所属清单微胶囊
pub fn is_cross_list_view(view_id: &str, search_query: &str) -> bool {
    if !search_query.trim().is_empty() {
        return true;
    }
    matches!(
        view_id,
        LIST_MY_DAY
            | LIST_IMPORTANT
            | LIST_ATTENTION
            | LIST_PLANNED
            | LIST_ASSIGNED
            | LIST_ALL
            | LIST_COMPLETED
            | LIST_OVERVIEW
    )
}

pub fn parse_due_date_opt(due_date: &str) -> Option<NaiveDate> {
    let trimmed = due_date.trim();
    if trimmed.is_empty() {
        return None;
    }
    NaiveDate::parse_from_str(trimmed, "%Y-%m-%d").ok()
}

/// 将任意截止日期字符串严格分类至 6 个互斥完备 MECE 时间桶
pub fn classify_due_bucket(due_date: &str, today: NaiveDate) -> DueTimeBucket {
    let Some(due) = parse_due_date_opt(due_date) else {
        return DueTimeBucket::NoDue;
    };
    let delta = (due - today).num_days();
    if delta < 0 {
        DueTimeBucket::Overdue
    } else if delta == 0 {
        DueTimeBucket::Today
    } else if delta == 1 {
        DueTimeBucket::Tomorrow
    } else if delta <= 6 {
        DueTimeBucket::Within7Days
    } else {
        DueTimeBucket::Future
    }
}

/// 判定未完成任务是否归属于「进行中 / 关注」大盘指标
pub fn is_in_progress_or_attention(task: &TodoTask) -> bool {
    !task.completed
        && (task.important
            || task_needs_attention(task)
            || matches!(
                task.work_state,
                WorkState::InProgress
                    | WorkState::Blocked
                    | WorkState::PendingDecision
                    | WorkState::ReadyForReview
            ))
}

/// 判定任务是否为超过 14 天未更新的无排期积压任务
pub fn is_stale_no_due_task(task: &TodoTask, today: NaiveDate, now_ms: i64) -> bool {
    if task.completed || classify_due_bucket(&task.due_date, today) != DueTimeBucket::NoDue {
        return false;
    }
    let last_touch = task.updated_at.max(task.created_at);
    last_touch > 0 && now_ms.saturating_sub(last_touch) >= STALE_NO_DUE_DAYS * MS_PER_DAY
}

pub fn unix_ms_to_local_date(ms: i64) -> Option<NaiveDate> {
    if ms <= 0 {
        return None;
    }
    Local
        .timestamp_millis_opt(ms)
        .single()
        .map(|dt| dt.date_naive())
}

pub fn task_completed_date(task: &TodoTask) -> Option<NaiveDate> {
    let ts = task
        .completed_at
        .filter(|&v| v > 0)
        .unwrap_or_else(|| task.updated_at.max(task.created_at));
    unix_ms_to_local_date(ts)
}

pub fn is_date_in_completed_range(
    done_date: Option<NaiveDate>,
    range: CompletedRange,
    today: NaiveDate,
) -> bool {
    match range {
        CompletedRange::All => true,
        CompletedRange::ThisWeek => {
            let Some(d) = done_date else { return false };
            let week_start = today - Duration::days(today.weekday().num_days_from_monday() as i64);
            d >= week_start
        }
        CompletedRange::ThisMonth => {
            let Some(d) = done_date else { return false };
            d.year() == today.year() && d.month() == today.month()
        }
    }
}

pub fn classify_completed_date_bucket(
    done_date: Option<NaiveDate>,
    today: NaiveDate,
) -> CompletedDateBucket {
    let Some(d) = done_date else {
        return CompletedDateBucket::Earlier;
    };
    if d >= today {
        return CompletedDateBucket::Today;
    }
    if d == today - Duration::days(1) {
        return CompletedDateBucket::Yesterday;
    }
    let week_start = today - Duration::days(today.weekday().num_days_from_monday() as i64);
    if d >= week_start {
        return CompletedDateBucket::ThisWeek;
    }
    if d.year() == today.year() && d.month() == today.month() {
        return CompletedDateBucket::ThisMonth;
    }
    CompletedDateBucket::Earlier
}

/// 一次线性扫描计算顶部 9 卡全部核心指标（严格数学闭合）
pub fn compute_overview_metrics(
    tasks: &[TodoTask],
    today: NaiveDate,
    now_ms: i64,
    completed_range: CompletedRange,
) -> OverviewMetrics {
    let mut m = OverviewMetrics::default();
    for t in tasks {
        if t.completed {
            m.completed_total += 1;
            if is_date_in_completed_range(task_completed_date(t), completed_range, today) {
                m.completed_in_range += 1;
            }
            continue;
        }
        m.all_active += 1;
        if is_in_progress_or_attention(t) {
            m.in_progress_or_attention += 1;
        }
        match classify_due_bucket(&t.due_date, today) {
            DueTimeBucket::Overdue => {
                m.overdue += 1;
                m.planned += 1;
            }
            DueTimeBucket::Today => {
                m.today += 1;
                m.planned += 1;
            }
            DueTimeBucket::Tomorrow => {
                m.tomorrow += 1;
                m.planned += 1;
            }
            DueTimeBucket::Within7Days => {
                m.within_7d += 1;
                m.planned += 1;
            }
            DueTimeBucket::Future => {
                m.future += 1;
                m.planned += 1;
            }
            DueTimeBucket::NoDue => {
                m.no_due += 1;
                if is_stale_no_due_task(t, today, now_ms) {
                    m.stale_no_due += 1;
                }
            }
        }
    }
    m
}

pub fn filter_tasks_for_overview_card(
    tasks: &[TodoTask],
    card: OverviewFilterCard,
    completed_range: CompletedRange,
    no_due_stale_only: bool,
    today: NaiveDate,
    now_ms: i64,
) -> Vec<TodoTask> {
    tasks
        .iter()
        .filter(|t| match card {
            OverviewFilterCard::AllActive => !t.completed,
            OverviewFilterCard::InProgressOrAttention => is_in_progress_or_attention(t),
            OverviewFilterCard::NoDue => {
                !t.completed
                    && classify_due_bucket(&t.due_date, today) == DueTimeBucket::NoDue
                    && (!no_due_stale_only || is_stale_no_due_task(t, today, now_ms))
            }
            OverviewFilterCard::Completed => {
                t.completed
                    && is_date_in_completed_range(task_completed_date(t), completed_range, today)
            }
            OverviewFilterCard::PlannedAll => {
                !t.completed && classify_due_bucket(&t.due_date, today) != DueTimeBucket::NoDue
            }
            OverviewFilterCard::Overdue => {
                !t.completed && classify_due_bucket(&t.due_date, today) == DueTimeBucket::Overdue
            }
            OverviewFilterCard::Today => {
                !t.completed && classify_due_bucket(&t.due_date, today) == DueTimeBucket::Today
            }
            OverviewFilterCard::Tomorrow => {
                !t.completed && classify_due_bucket(&t.due_date, today) == DueTimeBucket::Tomorrow
            }
            OverviewFilterCard::Within7Days => {
                !t.completed
                    && classify_due_bucket(&t.due_date, today) == DueTimeBucket::Within7Days
            }
            OverviewFilterCard::Future => {
                !t.completed && classify_due_bucket(&t.due_date, today) == DueTimeBucket::Future
            }
        })
        .cloned()
        .collect()
}

/// 组内标准排序：已逾期 -> 临期（按到期日升序）-> 重要 -> 阻塞/进行中 -> 创建时间倒序
pub fn compare_tasks_for_actionable_order(a: &TodoTask, b: &TodoTask, today: NaiveDate) -> Ordering {
    if a.completed && b.completed {
        let ta = a.completed_at.unwrap_or(a.updated_at.max(a.created_at));
        let tb = b.completed_at.unwrap_or(b.updated_at.max(b.created_at));
        return tb.cmp(&ta).then_with(|| a.id.cmp(&b.id));
    }
    let ba = classify_due_bucket(&a.due_date, today);
    let bb = classify_due_bucket(&b.due_date, today);
    ba.sort_rank()
        .cmp(&bb.sort_rank())
        .then_with(
            || match (parse_due_date_opt(&a.due_date), parse_due_date_opt(&b.due_date)) {
                (Some(da), Some(db)) => da.cmp(&db),
                _ => Ordering::Equal,
            },
        )
        .then_with(|| b.important.cmp(&a.important))
        .then_with(|| work_state_urgency_rank(a).cmp(&work_state_urgency_rank(b)))
        .then_with(|| b.created_at.cmp(&a.created_at))
        .then_with(|| a.id.cmp(&b.id))
}

fn work_state_urgency_rank(task: &TodoTask) -> u8 {
    if matches!(
        task.work_state,
        WorkState::Blocked | WorkState::PendingDecision
    ) || unresolved_error_count(task) > 0
        || unresolved_pending_count(task) > 0
    {
        0
    } else if matches!(task.work_state, WorkState::ReadyForReview) {
        1
    } else if matches!(task.work_state, WorkState::InProgress) {
        2
    } else if task.important {
        3
    } else {
        4
    }
}

pub fn resolve_list_dot_hex(list: Option<&TodoList>, pal: GpuiPalette) -> u32 {
    let Some(l) = list else { return 0x64748B };
    let tid = l.theme_id.trim();
    if !tid.is_empty() && tid != "neutral" {
        return ResolvedListTheme::resolve_for_view(&l.id, tid, pal).accent_hex;
    }
    match l.color.trim().to_ascii_lowercase().as_str() {
        "red" | "coral" | "berry" | "rose" => 0xE11D48,
        "orange" | "amber" | "peach" => 0xEA580C,
        "green" | "emerald" | "mint" => 0x16A34A,
        "teal" | "cyan" | "aqua" => 0x0D9488,
        "purple" | "violet" | "plum" | "lavender" => 0x7C3AED,
        "slate" | "gray" | "mist" => 0x64748B,
        "blue" | "cobalt" | "ice" => 0x2563EB,
        _ => pal.accent_hex,
    }
}

pub fn build_planned_timeline_groups(
    tasks: &[TodoTask],
    today: NaiveDate,
    preserve_explicit_sort: bool,
    pal: GpuiPalette,
) -> Vec<TaskAccordionGroup> {
    let mut buckets: HashMap<DueTimeBucket, Vec<TodoTask>> = HashMap::new();
    for t in tasks {
        let b = classify_due_bucket(&t.due_date, today);
        if b != DueTimeBucket::NoDue {
            buckets.entry(b).or_default().push(t.clone());
        }
    }
    let mut groups = Vec::new();
    for bucket in DueTimeBucket::PLANNED_ORDER {
        let Some(mut list) = buckets.remove(&bucket) else { continue };
        if list.is_empty() {
            continue;
        }
        if !preserve_explicit_sort {
            list.sort_by(|a, b| compare_tasks_for_actionable_order(a, b, today));
        }
        let overdue_count = if bucket == DueTimeBucket::Overdue { list.len() } else { 0 };
        groups.push(TaskAccordionGroup {
            key: format!("planned_{}", bucket.key()),
            title: bucket.timeline_label().to_string(),
            dot_hex: bucket.accent_hex(pal),
            target_list_id: None,
            overdue_count,
            tasks: list,
        });
    }
    groups
}

pub fn build_list_accordion_groups(
    tasks: &[TodoTask],
    lists: &[TodoList],
    today: NaiveDate,
    preserve_explicit_sort: bool,
    sort_by_urgency_and_count: bool,
    pal: GpuiPalette,
    key_prefix: &str,
) -> (Vec<TaskAccordionGroup>, Vec<ClearedListSummary>) {
    let list_map: HashMap<&str, &TodoList> = lists.iter().map(|l| (l.id.as_str(), l)).collect();
    let mut by_list: HashMap<String, Vec<TodoTask>> = HashMap::new();
    for t in tasks {
        let normalized_id = if t.list_id.trim().is_empty()
            || t.list_id == LIST_TASKS
            || !list_map.contains_key(t.list_id.as_str())
        {
            LIST_TASKS.to_string()
        } else {
            t.list_id.clone()
        };
        by_list.entry(normalized_id).or_default().push(t.clone());
    }

    let mut groups = Vec::new();
    let mut cleared = Vec::new();
    for list in lists {
        if let Some(mut items) = by_list.remove(&list.id) {
            if !preserve_explicit_sort {
                items.sort_by(|a, b| compare_tasks_for_actionable_order(a, b, today));
            }
            let overdue_count = items
                .iter()
                .filter(|t| !t.completed && classify_due_bucket(&t.due_date, today) == DueTimeBucket::Overdue)
                .count();
            groups.push(TaskAccordionGroup {
                key: format!("{key_prefix}_{}", list.id),
                title: list.name.clone(),
                dot_hex: resolve_list_dot_hex(Some(list), pal),
                target_list_id: Some(list.id.clone()),
                overdue_count,
                tasks: items,
            });
        } else {
            cleared.push(ClearedListSummary {
                id: list.id.clone(),
                name: list.name.clone(),
                dot_hex: resolve_list_dot_hex(Some(list), pal),
            });
        }
    }

    if let Some(mut inbox_items) = by_list.remove(LIST_TASKS) {
        if !preserve_explicit_sort {
            inbox_items.sort_by(|a, b| compare_tasks_for_actionable_order(a, b, today));
        }
        let overdue_count = inbox_items
            .iter()
            .filter(|t| !t.completed && classify_due_bucket(&t.due_date, today) == DueTimeBucket::Overdue)
            .count();
        groups.push(TaskAccordionGroup {
            key: format!("{key_prefix}_{LIST_TASKS}"),
            title: i18n::tr_zh_str("收集箱"),
            dot_hex: resolve_list_dot_hex(None, pal),
            target_list_id: Some(LIST_TASKS.to_string()),
            overdue_count,
            tasks: inbox_items,
        });
    }

    if sort_by_urgency_and_count {
        groups.sort_by(|a, b| {
            let a_urgent = a
                .tasks
                .first()
                .map(|t| classify_due_bucket(&t.due_date, today).sort_rank())
                .unwrap_or(5);
            let b_urgent = b
                .tasks
                .first()
                .map(|t| classify_due_bucket(&t.due_date, today).sort_rank())
                .unwrap_or(5);
            b.overdue_count
                .cmp(&a.overdue_count)
                .then_with(|| a_urgent.cmp(&b_urgent))
                .then_with(|| b.tasks.len().cmp(&a.tasks.len()))
                .then_with(|| a.title.cmp(&b.title))
        });
    }
    (groups, cleared)
}

pub fn build_time_accordion_groups(
    tasks: &[TodoTask],
    is_completed_mode: bool,
    today: NaiveDate,
    pal: GpuiPalette,
) -> Vec<TaskAccordionGroup> {
    if is_completed_mode {
        let mut buckets: HashMap<CompletedDateBucket, Vec<TodoTask>> = HashMap::new();
        for t in tasks {
            let b = classify_completed_date_bucket(task_completed_date(t), today);
            buckets.entry(b).or_default().push(t.clone());
        }
        let mut groups = Vec::new();
        for b in CompletedDateBucket::ORDER {
            let Some(mut items) = buckets.remove(&b) else { continue };
            if items.is_empty() {
                continue;
            }
            items.sort_by(|a, b| compare_tasks_for_actionable_order(a, b, today));
            groups.push(TaskAccordionGroup {
                key: format!("ov_{}", b.key()),
                title: b.label().to_string(),
                dot_hex: b.accent_hex(pal),
                target_list_id: None,
                overdue_count: 0,
                tasks: items,
            });
        }
        return groups;
    }

    let mut buckets: HashMap<DueTimeBucket, Vec<TodoTask>> = HashMap::new();
    for t in tasks {
        buckets
            .entry(classify_due_bucket(&t.due_date, today))
            .or_default()
            .push(t.clone());
    }
    let all_order = [
        DueTimeBucket::Overdue,
        DueTimeBucket::Today,
        DueTimeBucket::Tomorrow,
        DueTimeBucket::Within7Days,
        DueTimeBucket::Future,
        DueTimeBucket::NoDue,
    ];
    let mut groups = Vec::new();
    for b in all_order {
        let Some(mut items) = buckets.remove(&b) else { continue };
        if items.is_empty() {
            continue;
        }
        items.sort_by(|a, b| compare_tasks_for_actionable_order(a, b, today));
        let overdue_count = if b == DueTimeBucket::Overdue { items.len() } else { 0 };
        groups.push(TaskAccordionGroup {
            key: format!("ov_time_{}", b.key()),
            title: b.timeline_label().to_string(),
            dot_hex: b.accent_hex(pal),
            target_list_id: None,
            overdue_count,
            tasks: items,
        });
    }
    groups
}

pub fn build_work_state_accordion_groups(
    tasks: &[TodoTask],
    today: NaiveDate,
    pal: GpuiPalette,
) -> Vec<TaskAccordionGroup> {
    let mut buckets: [Vec<TodoTask>; 5] = Default::default();
    for t in tasks {
        buckets[(work_state_urgency_rank(t) as usize).min(4)].push(t.clone());
    }
    let specs: [(&str, SharedString, u32); 5] = [
        ("ov_ws_blocked", i18n::tr_zh("阻塞与待定"), 0xE11D48),
        ("ov_ws_review", i18n::tr_zh("待验收"), pal.accent_hex),
        ("ov_ws_progress", i18n::tr_zh("进行中"), 0x0D9488),
        ("ov_ws_important", i18n::tr_zh("重要关注"), 0xD97706),
        ("ov_ws_todo", i18n::tr_zh("待处理"), 0x64748B),
    ];
    let mut groups = Vec::new();
    for (idx, (key, title, hex)) in specs.into_iter().enumerate() {
        let mut items = std::mem::take(&mut buckets[idx]);
        if items.is_empty() {
            continue;
        }
        items.sort_by(|a, b| compare_tasks_for_actionable_order(a, b, today));
        let overdue_count = items
            .iter()
            .filter(|t| !t.completed && classify_due_bucket(&t.due_date, today) == DueTimeBucket::Overdue)
            .count();
        groups.push(TaskAccordionGroup {
            key: key.to_string(),
            title: title.to_string(),
            dot_hex: hex,
            target_list_id: None,
            overdue_count,
            tasks: items,
        });
    }
    groups
}

/// 增强到期日展示语义色（明确区分：逾期柔红 / 今天主题色 / 明天琥珀 / 一周内翠绿 / 7 天后未来靛紫）
pub fn due_date_semantic_color(
    due_date: &str,
    due_urgency: DueUrgency,
    today: NaiveDate,
    pal: GpuiPalette,
) -> Hsla {
    match due_urgency {
        DueUrgency::Overdue => pal.danger,
        DueUrgency::Today => pal.accent_text,
        DueUrgency::Tomorrow => pal.warning,
        DueUrgency::Upcoming => match classify_due_bucket(due_date, today) {
            DueTimeBucket::Within7Days => pal.success,
            DueTimeBucket::Future => {
                if pal.dark { rgb(0xA78BFA) } else { rgb(0x6D28D9) }
            }
            _ => pal.text_secondary,
        },
        DueUrgency::Archived | DueUrgency::None => pal.text_muted,
    }
}

// ─────────────────────────────────────────────────────────────────────────────
// TodoAppView UI 交互与世界级 GPUI 渲染实现
// ─────────────────────────────────────────────────────────────────────────────

impl TodoAppView {
    pub(super) fn toggle_overview_view(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_view == LIST_OVERVIEW && self.search_query.trim().is_empty() {
            self.return_from_overview(window, cx);
        } else {
            self.activate_view(LIST_OVERVIEW, false, Some(window), cx);
        }
    }

    pub(super) fn return_from_overview(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let candidate = self.overview_state.return_view.clone();
        let target = if candidate.is_empty() || candidate == LIST_OVERVIEW {
            LIST_MY_DAY.to_string()
        } else {
            let is_builtin = matches!(
                candidate.as_str(),
                LIST_MY_DAY | LIST_IMPORTANT | LIST_ATTENTION | LIST_PLANNED | LIST_ASSIGNED
                    | LIST_ALL | LIST_TASKS | LIST_COMPLETED
            );
            if is_builtin || self.store.database().lists.iter().any(|l| l.id == candidate) {
                candidate
            } else {
                LIST_MY_DAY.to_string()
            }
        };
        self.activate_view(target, false, Some(window), cx);
    }

    /// 顶部标题栏右侧「汇总」按钮（宽窗态，位于「导入待办」左侧）
    pub(super) fn render_topbar_overview_button(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.active_view == LIST_OVERVIEW && self.search_query.trim().is_empty();
        let today = Local::now().date_naive();
        let has_overdue = self
            .store
            .database()
            .tasks
            .iter()
            .any(|t| !t.completed && classify_due_bucket(&t.due_date, today) == DueTimeBucket::Overdue);

        titlebar_clickable(
            h_dir()
                .id("todo-top-overview")
                .h(spx(BTN_H_COMPACT))
                .px(spx(9.5))
                .rounded(px(R_CONTROL))
                .gap(px(5.0))
                .items_center()
                .cursor_pointer()
                .bg(if active { pal.accent_soft } else { gpui_kit::transparent_black() })
                .border_1()
                .border_color(if active { pal.accent_border } else { gpui_kit::transparent_black() })
                .hover(move |s| s.bg(if active { pal.accent_soft } else { pal.wash_strong })),
        )
        .tooltip(|w, cx| {
            Tooltip::new(i18n::tr_zh("待办汇总驾驶舱（再次点击或按 Esc 返回）")).build(w, cx)
        })
        .on_click(cx.listener(|this, _, window, cx| this.toggle_overview_view(window, cx)))
        .child(
            lucide_svg("chart-column", 13.5)
                .flex_shrink_0()
                .text_color(if active { pal.accent_text } else { pal.text_secondary }),
        )
        .child(
            div()
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(if active { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                .text_color(if active { pal.accent_text } else { pal.text_primary })
                .whitespace_nowrap()
                .child(i18n::tr_zh("汇总")),
        )
        .when(has_overdue && !active, |row| {
            row.child(div().size(px(5.5)).flex_shrink_0().rounded(px(99.0)).bg(pal.danger))
        })
    }

    /// 顶部标题栏右侧「汇总」紧凑图标按钮（窄窗 / 置顶微窗态）
    pub(super) fn render_topbar_overview_button_compact(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let active = self.active_view == LIST_OVERVIEW && self.search_query.trim().is_empty();
        titlebar_clickable(
            div()
                .id("todo-top-overview-compact")
                .size(px(BTN_H_COMPACT))
                .rounded(px(R_CONTROL))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .bg(if active { pal.accent_soft } else { gpui_kit::transparent_black() })
                .border_1()
                .border_color(if active { pal.accent_border } else { gpui_kit::transparent_black() })
                .hover(move |s| s.bg(if active { pal.accent_soft } else { pal.wash_strong })),
        )
        .tooltip(|w, cx| {
            Tooltip::new(i18n::tr_zh("待办汇总驾驶舱（再次点击或按 Esc 返回）")).build(w, cx)
        })
        .on_click(cx.listener(|this, _, window, cx| this.toggle_overview_view(window, cx)))
        .child(
            lucide_svg("chart-column", 13.5)
                .text_color(if active { pal.accent_text } else { pal.text_secondary }),
        )
    }

    /// 跨清单三要素 #1：所属清单来源微胶囊
    pub(super) fn render_task_list_origin_badge(
        &self,
        task: &TodoTask,
        pal: GpuiPalette,
    ) -> impl IntoElement {
        let list_opt = self.store.database().lists.iter().find(|l| l.id == task.list_id);
        let label = list_opt
            .map(|l| l.name.clone())
            .unwrap_or_else(|| i18n::tr_zh_str("收集箱"));
        let dot_hex = resolve_list_dot_hex(list_opt, pal);

        h_dir()
            .px(px(6.0))
            .py(px(1.0))
            .rounded(px(4.5))
            .bg(hex_alpha(dot_hex, if pal.dark { 0x22 } else { 0x11 }))
            .border_1()
            .border_color(hex_alpha(dot_hex, if pal.dark { 0x3D } else { 0x24 }))
            .gap(px(4.0))
            .items_center()
            .child(div().size(px(5.5)).flex_shrink_0().rounded(px(99.0)).bg(rgb(dot_hex)))
            .child(
                div()
                    .max_w(spx(136.0))
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_secondary)
                    .truncate()
                    .child(label),
            )
    }

    /// 跨清单三要素 #2：子步骤进度微胶囊（`2/5 步`，全完柔绿，进行中柔主题色，等宽数字）
    pub(super) fn render_task_step_progress_badge(
        steps_done: usize,
        steps_total: usize,
        pal: GpuiPalette,
    ) -> impl IntoElement {
        let all_done = steps_total > 0 && steps_done == steps_total;
        let in_progress = steps_done > 0 && steps_done < steps_total;
        let (icon, fg, bg_hex) = if all_done {
            ("check-circle-2", pal.success, 0x16A34A)
        } else if in_progress {
            ("list-ordered", pal.accent_text, pal.accent_hex)
        } else {
            ("list-ordered", pal.text_secondary, 0x64748B)
        };
        let done_s = steps_done.to_string();
        let total_s = steps_total.to_string();
        h_dir()
            .px(px(5.5))
            .py(px(1.0))
            .rounded(px(4.5))
            .bg(hex_alpha(bg_hex, if pal.dark { 0x24 } else { 0x12 }))
            .gap(px(3.5))
            .items_center()
            .child(lucide_svg(icon, 10.5).flex_shrink_0().text_color(fg))
            .child(
                div()
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .tabular_nums()
                    .text_color(fg)
                    .whitespace_nowrap()
                    .child(i18n::tr_zh_fmt(
                        "{{done}}/{{total}} 步",
                        &[("done", done_s.as_str()), ("total", total_s.as_str())],
                    )),
            )
    }

    /// 跨清单行尾「+ 我的一天」顺手切换微图标按钮
    pub(super) fn render_task_my_day_quick_btn(
        task: &TodoTask,
        single_line_row: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let tid_day = task.id.clone();
        let in_day = task.in_my_day;
        div()
            .id(SharedString::from(format!("myday-quick-{}", task.id)))
            .when(!single_line_row, |d| d.mt(px(-1.0)))
            .size(spx(26.0))
            .flex_shrink_0()
            .rounded(px(R_CONTROL))
            .flex()
            .items_center()
            .justify_center()
            .cursor_pointer()
            .bg(if in_day {
                hex_alpha(0xD97706, if pal.dark { 0x24 } else { 0x14 })
            } else {
                gpui_kit::transparent_black()
            })
            .hover(|s| s.bg(pal.wash_strong))
            .tooltip(move |w, cx| {
                let tip = if in_day {
                    i18n::tr_zh("移出「我的一天」")
                } else {
                    i18n::tr_zh("添加到「我的一天」")
                };
                Tooltip::new(tip).build(w, cx)
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                if let Err(e) = this.store.toggle_my_day(&tid_day) {
                    this.report_store_error(&e);
                }
                this.reconcile_selected_task_context(Some(window), cx);
                this.release_input_focus(window, cx);
            }))
            .child(lucide_svg("sun", 13.5).text_color(if in_day {
                pal.warning
            } else {
                pal.text_muted.opacity(0.68)
            }))
    }

    /// 「全部任务」页头右侧轻巧视图切态微胶囊（`按清单分组` 默认 / `平铺列表`）
    pub(super) fn render_all_view_mode_toggle(
        &self,
        list_theme: &ResolvedListTheme,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let mode = self.overview_state.all_view_mode;
        let immersive = list_theme.immersive_canvas;
        let track_bg = if immersive { rgba(0x00000038).into() } else { pal.control_track };
        let track_border = if immersive { rgba(0xFFFFFF2A).into() } else { pal.border_hairline };
        let active_bg = if immersive { rgba(0xFFFFFF2E).into() } else { pal.control_active };

        let make_seg = |id: &'static str,
                        target: AllViewMode,
                        icon: &'static str,
                        label: SharedString,
                        cx: &mut Context<Self>| {
            let selected = mode == target;
            let fg = if selected { list_theme.header_text } else { list_theme.header_subtext };
            h_dir()
                .id(id)
                .h(px(24.0))
                .px(px(8.0))
                .rounded(px(5.5))
                .gap(px(4.5))
                .items_center()
                .cursor_pointer()
                .bg(if selected { active_bg } else { gpui_kit::transparent_black() })
                .when(selected && !immersive, |d| d.shadow(pill_shadows(pal.dark)))
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.overview_state.all_view_mode = target;
                    cx.notify();
                }))
                .child(lucide_svg(icon, 12.0).flex_shrink_0().text_color(fg))
                .child(
                    div()
                        .text_size(fpx(TYPE_CAPTION))
                        .font_weight(if selected { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                        .text_color(fg)
                        .whitespace_nowrap()
                        .child(label),
                )
        };

        h_dir()
            .p(px(2.5))
            .rounded(px(R_CONTROL))
            .bg(track_bg)
            .border_1()
            .border_color(track_border)
            .gap(px(2.0))
            .items_center()
            .child(make_seg("all-mode-grouped", AllViewMode::Grouped, "layers", i18n::tr_zh("按清单分组"), cx))
            .child(make_seg("all-mode-flat", AllViewMode::Flat, "list", i18n::tr_zh("平铺列表"), cx))
    }

    /// 清单/智能视图通用空态占位块（含「我的一天」空态顺手引导前往待办汇总按钮）
    pub(super) fn render_empty_list_placeholder(
        &self,
        show_bottom_add_bar: bool,
        global_active_count: usize,
        list_theme: &ResolvedListTheme,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let immersive = list_theme.immersive_canvas;
        let show_my_day_cta = self.active_view == LIST_MY_DAY
            && self.search_query.trim().is_empty()
            && global_active_count > 0;

        v_flex()
            .flex_1()
            .items_center()
            .justify_center()
            .px(px(16.0))
            .py(px(44.0))
            .gap(px(10.0))
            .child(
                div()
                    .size(px(42.0))
                    .rounded(px(R_CARD))
                    .bg(if immersive { rgba(0x00000030).into() } else { pal.surface_elevated })
                    .border_1()
                    .border_color(if immersive { rgba(0xFFFFFF33).into() } else { pal.border_hairline })
                    .flex()
                    .items_center()
                    .justify_center()
                    .child(lucide_svg("square-check", 19.0).text_color(list_theme.header_text)),
            )
            .child(
                div()
                    .text_center()
                    .text_size(fpx(TYPE_SUBHEAD))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(list_theme.header_text)
                    .child(i18n::tr_zh("当前清单一片清净")),
            )
            .child(
                div()
                    .text_center()
                    .text_size(fpx(TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(list_theme.header_subtext)
                    .child(if show_bottom_add_bar {
                        i18n::tr_zh("在下方输入任务按 Enter 秒创建，Shift+Enter 换行，支持 #标签")
                    } else {
                        i18n::tr_zh("已完成的待办将汇总归档在此")
                    }),
            )
            .when(show_my_day_cta, |col| {
                col.child(
                    h_dir()
                        .id("my-day-empty-goto-overview")
                        .mt(spx(4.0))
                        .px(spx(13.0))
                        .py(spx(6.5))
                        .rounded(px(99.0))
                        .gap(spx(6.0))
                        .items_center()
                        .cursor_pointer()
                        .bg(if immersive { rgba(0x00000038).into() } else { pal.surface_elevated })
                        .border_1()
                        .border_color(if immersive { rgba(0xFFFFFF34).into() } else { pal.border_subtle })
                        .hover(move |s| {
                            s.bg(if immersive { rgba(0x00000054).into() } else { pal.wash_strong })
                        })
                        .on_click(cx.listener(|this, _, window, cx| {
                            this.activate_view(LIST_OVERVIEW, false, Some(window), cx);
                        }))
                        .child(lucide_svg("chart-column", 13.5).flex_shrink_0().text_color(list_theme.header_text))
                        .child(
                            div()
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(FontWeight::SEMIBOLD)
                                .text_color(list_theme.header_text)
                                .child(i18n::tr_zh("前往待办汇总挑选今日任务")),
                        ),
                )
            })
    }

    /// 常规清单底部的「已完成」折叠分组与分页加载器（自 `todo/mod.rs` 下沉，保持核心文件精干）
    pub(super) fn render_done_tasks_section(
        &self,
        done_tasks: &[TodoTask],
        effective_show_completed: bool,
        use_drawer_nav: bool,
        list_theme: &ResolvedListTheme,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let immersive = list_theme.immersive_canvas;
        let done_len = done_tasks.len();
        let visible_done_count = done_len.min(self.completed_visible_limit);
        let remaining_done = done_len.saturating_sub(visible_done_count);
        let pad_x = px(if use_drawer_nav { 12.0 } else { 18.0 });

        v_flex().w_full().flex_shrink_0()
            .child(
                h_dir().id("toggle-done-sec").w_full().flex_shrink_0().px(pad_x).pt(px(12.0)).pb(px(6.0)).items_center()
                    .child(
                        h_dir().id("toggle-done-pill").gap(px(6.0)).px(px(11.0)).py(px(4.5))
                            .rounded(px(TASK_CARD_RADIUS)).cursor_pointer().items_center()
                            .bg(if immersive { rgba(0x00000038) } else if pal.dark { rgba(0xFFFFFF12) } else { rgba(0x0F172A0B) })
                            .border_1().border_color(if immersive { rgba(0xFFFFFF26).into() } else { pal.border_hairline })
                            .hover(move |s| s.bg(if immersive { rgba(0x0000004E).into() } else { pal.wash_strong }))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.active_view != LIST_COMPLETED {
                                    this.show_completed = !this.show_completed;
                                    cx.notify();
                                }
                            }))
                            .child(lucide_svg(if effective_show_completed { "chevron-down" } else { icon_chevron_forward() }, 13.0).flex_shrink_0().text_color(list_theme.header_text))
                            .child(div().text_size(fpx(TYPE_CAPTION)).font_weight(FontWeight::SEMIBOLD).text_color(list_theme.header_text).child(i18n::tr_zh("已完成")))
                            .child(div().text_size(fpx(TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).tabular_nums().text_color(list_theme.header_subtext).child(done_len.to_string())),
                    ),
            )
            .when(effective_show_completed, |c2| {
                c2.children(done_tasks.iter().take(visible_done_count).enumerate().map(|(idx, t)| {
                    self.render_task_row(t, idx + 1 < visible_done_count, use_drawer_nav, list_theme, pal, cx)
                }))
                .when(remaining_done > 0, |c3| {
                    let next_s = remaining_done.min(COMPLETED_PAGE_STEP).to_string();
                    let rem_s = remaining_done.to_string();
                    c3.child(
                        h_dir().w_full().flex_shrink_0().flex_wrap().px(pad_x).pt(px(8.0)).pb(px(12.0))
                            .gap(px(8.0)).items_center().justify_center()
                            .child(
                                div().id("todo-load-more-done").px(px(12.0)).py(px(5.0)).rounded(px(99.0)).cursor_pointer()
                                    .bg(if immersive { rgba(0x00000038).into() } else { pal.surface_bg })
                                    .border_1().border_color(if immersive { rgba(0xFFFFFF2E).into() } else { pal.border_subtle })
                                    .hover(move |s| s.bg(if immersive { rgba(0x00000050).into() } else { pal.wash_strong }))
                                    .text_size(fpx(TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).tabular_nums()
                                    .text_color(list_theme.header_text)
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.completed_visible_limit = this.completed_visible_limit.saturating_add(COMPLETED_PAGE_STEP);
                                        cx.notify();
                                    }))
                                    .child(i18n::tr_zh_fmt("再加载 {{next}} 条（剩余 {{remaining}} 条）", &[("next", next_s.as_str()), ("remaining", rem_s.as_str())])),
                            )
                            .child(
                                div().id("todo-show-all-done").px(px(10.0)).py(px(5.0)).rounded(px(99.0)).cursor_pointer()
                                    .text_size(fpx(TYPE_CAPTION)).font_weight(FontWeight::MEDIUM)
                                    .text_color(list_theme.header_subtext).hover(|s| s.bg(rgba(0x00000024)))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.completed_visible_limit = done_len;
                                        cx.notify();
                                    }))
                                    .child(i18n::tr_zh("展开全部")),
                            ),
                    )
                })
            })
    }

    /// 通用手风琴分组渲染原语
    #[allow(clippy::too_many_arguments)]
    fn render_accordion_group_section(
        &self,
        group: &TaskAccordionGroup,
        collapsed: bool,
        use_drawer_nav: bool,
        list_theme: &ResolvedListTheme,
        pal: GpuiPalette,
        toggle_scope: AccordionToggleScope,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let immersive = list_theme.immersive_canvas;
        let gkey = group.key.clone();
        let jump_list_id = group.target_list_id.clone();
        let count_str = group.tasks.len().to_string();
        let overdue_str = group.overdue_count.to_string();
        let pill_bg: Hsla = if immersive { rgba(0x00000038).into() } else if pal.dark { rgba(0xFFFFFF10).into() } else { rgba(0x0F172A0A).into() };
        let pill_hover: Hsla = if immersive { rgba(0x00000050).into() } else { pal.wash_strong };
        let pill_border: Hsla = if immersive { rgba(0xFFFFFF26).into() } else { pal.border_hairline };
        let task_len = group.tasks.len();

        v_flex().w_full().flex_shrink_0()
            .child(
                h_dir().w_full().px(spx(if use_drawer_nav { 12.0 } else { 18.0 })).pt(spx(10.0)).pb(spx(4.0))
                    .items_center().justify_between().gap(spx(8.0))
                    .child(
                        h_dir().id(SharedString::from(format!("acc-hdr-{}", group.key)))
                            .px(spx(10.0)).py(spx(4.5)).rounded(px(TASK_CARD_RADIUS))
                            .bg(pill_bg).border_1().border_color(pill_border).hover(move |s| s.bg(pill_hover))
                            .gap(spx(6.5)).items_center().cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                let set = match toggle_scope {
                                    AccordionToggleScope::Overview => &mut this.overview_state.overview_collapsed,
                                    AccordionToggleScope::Planned => &mut this.overview_state.planned_collapsed,
                                    AccordionToggleScope::AllGrouped => &mut this.overview_state.all_collapsed,
                                };
                                if !set.remove(&gkey) { set.insert(gkey.clone()); }
                                cx.notify();
                            }))
                            .child(lucide_svg(if collapsed { icon_chevron_forward() } else { "chevron-down" }, 13.0).flex_shrink_0().text_color(list_theme.header_subtext))
                            .child(div().size(px(7.5)).flex_shrink_0().rounded(px(99.0)).bg(rgb(group.dot_hex)))
                            .child(div().text_size(fpx(TYPE_BODY)).font_weight(FontWeight::SEMIBOLD).text_color(list_theme.header_text).child(group.title.clone()))
                            .child(
                                div().px(px(6.5)).py(px(0.5)).rounded(px(99.0))
                                    .bg(if immersive { rgba(0xFFFFFF22).into() } else { pal.control_track })
                                    .text_size(fpx(TYPE_CAPTION)).font_weight(FontWeight::SEMIBOLD).tabular_nums()
                                    .text_color(list_theme.header_text).child(count_str),
                            )
                            .when(group.overdue_count > 0 && group.target_list_id.is_some(), |row| {
                                row.child(
                                    div().px(px(6.0)).py(px(0.5)).rounded(px(99.0))
                                        .bg(hex_alpha(0xE11D48, if pal.dark { 0x36 } else { 0x1A }))
                                        .text_size(fpx(TYPE_CAPTION)).font_weight(FontWeight::SEMIBOLD).tabular_nums()
                                        .text_color(if immersive { rgb(0xFDA4AF) } else { pal.danger })
                                        .child(i18n::tr_zh_fmt("含 {{count}} 逾期", &[("count", overdue_str.as_str())])),
                                )
                            }),
                    )
                    .when_some(jump_list_id, |row, target_id| {
                        row.child(
                            div().id(SharedString::from(format!("acc-jump-{}", group.key)))
                                .size(spx(26.0)).rounded(px(R_CONTROL)).flex().items_center().justify_center().cursor_pointer()
                                .bg(if immersive { rgba(0x00000028).into() } else { gpui_kit::transparent_black() })
                                .hover(move |s| s.bg(pill_hover))
                                .tooltip(|w, cx| Tooltip::new(i18n::tr_zh("进入此清单")).build(w, cx))
                                .on_click(cx.listener(move |this, _, window, cx| {
                                    this.activate_view(target_id.clone(), false, Some(window), cx);
                                }))
                                .child(lucide_svg("arrow-up-right", 13.5).text_color(list_theme.header_subtext)),
                        )
                    }),
            )
            .when(!collapsed, |col| {
                col.children(group.tasks.iter().enumerate().map(|(idx, t)| {
                    self.render_task_row(t, idx + 1 < task_len, use_drawer_nav, list_theme, pal, cx)
                }))
            })
    }

    /// 第一层补强 #2：「已计划 (`LIST_PLANNED`)」完整 5 段 MECE 可折叠时间轴主体
    pub(super) fn render_planned_timeline_body(
        &self,
        active_tasks: &[TodoTask],
        has_explicit_sort: bool,
        use_drawer_nav: bool,
        list_theme: &ResolvedListTheme,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let groups =
            build_planned_timeline_groups(active_tasks, Local::now().date_naive(), has_explicit_sort, pal);
        v_flex()
            .w_full()
            .flex_shrink_0()
            .pb(spx(4.0))
            .children(groups.iter().map(|g| {
                let collapsed = self.overview_state.planned_collapsed.contains(&g.key);
                self.render_accordion_group_section(
                    g,
                    collapsed,
                    use_drawer_nav,
                    list_theme,
                    pal,
                    AccordionToggleScope::Planned,
                    cx,
                )
            }))
    }

    /// 第一层补强 #3：「全部任务 (`LIST_ALL`)」有排期/重要优先 + 按客户清单折叠分组主体
    pub(super) fn render_all_grouped_body(
        &self,
        active_tasks: &[TodoTask],
        has_explicit_sort: bool,
        use_drawer_nav: bool,
        list_theme: &ResolvedListTheme,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (groups, _) = build_list_accordion_groups(
            active_tasks,
            &self.store.database().lists,
            Local::now().date_naive(),
            has_explicit_sort,
            !has_explicit_sort,
            pal,
            "all_list",
        );
        v_flex()
            .w_full()
            .flex_shrink_0()
            .pb(spx(4.0))
            .children(groups.iter().map(|g| {
                let collapsed = self.overview_state.all_collapsed.contains(&g.key);
                self.render_accordion_group_section(
                    g,
                    collapsed,
                    use_drawer_nav,
                    list_theme,
                    pal,
                    AccordionToggleScope::AllGrouped,
                    cx,
                )
            }))
    }

    /// 单枚 Bento 指标卡微雕渲染原语（由 `BentoCardSpec` 数据驱动，零样板冗余）
    fn render_bento_metric_card(
        &self,
        spec: BentoCardSpec,
        list_theme: &ResolvedListTheme,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement + use<> {
        let selected = self.overview_state.active_card == spec.card;
        let is_zero = spec.count == 0;
        let strip_color: Hsla = rgb(spec.strip_hex);
        let overdue_alert = spec.is_overdue_card && spec.count > 0;

        let card_bg = if selected {
            hex_alpha(spec.strip_hex, if pal.dark { 0x26 } else { 0x12 })
        } else if overdue_alert {
            hex_alpha(0xE11D48, if pal.dark { 0x1A } else { 0x0A })
        } else {
            list_theme.task_card_bg
        };
        let card_hover = if selected {
            hex_alpha(spec.strip_hex, if pal.dark { 0x30 } else { 0x18 })
        } else {
            list_theme.task_card_hover
        };
        let card_border = if selected {
            hex_alpha(spec.strip_hex, if pal.dark { 0x99 } else { 0x7A })
        } else if overdue_alert {
            hex_alpha(0xE11D48, if pal.dark { 0x62 } else { 0x42 })
        } else {
            list_theme.task_card_border
        };

        let num_color = if is_zero {
            pal.text_muted.opacity(0.62)
        } else if spec.is_overdue_card {
            pal.danger
        } else if selected && !pal.dark {
            strip_color
        } else {
            pal.text_primary
        };
        let icon_color = if is_zero && !selected {
            pal.text_muted.opacity(0.55)
        } else if selected || overdue_alert {
            strip_color
        } else {
            strip_color.opacity(if pal.dark { 0.85 } else { 0.80 })
        };
        let bar_color = if selected {
            strip_color
        } else if is_zero {
            pal.border_hairline
        } else {
            strip_color.opacity(if pal.dark { 0.58 } else { 0.48 })
        };

        let label = spec.card.label();
        let label_for_tip = label.clone();

        v_flex()
            .id(spec.id)
            .flex_1()
            .min_w(spx(68.0))
            .rounded(spx(10.0))
            .overflow_hidden()
            .bg(card_bg)
            .border_1()
            .border_color(card_border)
            .shadow(if selected { card_shadows(pal.dark) } else { pill_shadows(pal.dark) })
            .cursor_pointer()
            .hover(move |s| s.bg(card_hover))
            .tooltip(move |w, cx| Tooltip::new(label_for_tip.clone()).build(w, cx))
            .on_click(cx.listener(move |this, _, _, cx| {
                this.overview_state.select_card(spec.card);
                cx.notify();
            }))
            .child(
                v_flex()
                    .w_full()
                    .px(spx(10.5))
                    .pt(spx(9.0))
                    .pb(spx(7.5))
                    .gap(spx(4.5))
                    .child(
                        h_dir()
                            .w_full()
                            .items_center()
                            .justify_between()
                            .gap(spx(4.0))
                            .child(
                                div()
                                    .text_size(fpx(TYPE_DISPLAY))
                                    .line_height(px(scale_dim(23.0)))
                                    .font_weight(FontWeight::BOLD)
                                    .tabular_nums()
                                    .text_color(num_color)
                                    .child(spec.count.to_string()),
                            )
                            .child(
                                h_dir()
                                    .items_center()
                                    .gap(spx(4.0))
                                    .when_some(spec.stale_badge.filter(|&n| n > 0), |row, n| {
                                        let n_s = n.to_string();
                                        row.child(
                                            div()
                                                .id("overview-stale-badge-tip")
                                                .px(px(5.0))
                                                .py(px(1.0))
                                                .rounded(px(99.0))
                                                .bg(hex_alpha(0xEA580C, if pal.dark { 0x36 } else { 0x1A }))
                                                .text_size(fpx(TYPE_CAPTION))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .tabular_nums()
                                                .text_color(pal.warning)
                                                .tooltip(|w, cx| {
                                                    Tooltip::new(i18n::tr_zh("超过 14 天未更新的无排期任务"))
                                                        .build(w, cx)
                                                })
                                                .child(i18n::tr_zh_fmt("久置 {{count}}", &[("count", n_s.as_str())])),
                                        )
                                    })
                                    .child(lucide_svg(spec.icon, scale_dim(13.5)).text_color(icon_color)),
                            ),
                    )
                    .child(
                        div()
                            .w_full()
                            .text_start_dir()
                            .text_size(fpx(TYPE_CAPTION))
                            .font_weight(if selected { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                            .text_color(if selected { pal.text_primary } else { pal.text_secondary })
                            .truncate()
                            .child(label),
                    ),
            )
            .child(div().w_full().h(px(3.0)).bg(bar_color))
    }

    /// 渲染顶部双区 Bento 矩阵（左 4 全局态势 | 右 5 完整 MECE 时间轴 + 可点击「已计划 · N」组头）
    fn render_overview_bento_header(
        &self,
        metrics: OverviewMetrics,
        canvas_w: f32,
        use_drawer_nav: bool,
        list_theme: &ResolvedListTheme,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let wide_single_row = canvas_w >= 860.0 && !use_drawer_nav;
        let ultra_narrow = canvas_w < 430.0;
        let pad_x = spx(if use_drawer_nav { 12.0 } else { 18.0 });

        let left_specs = [
            BentoCardSpec::new("ov-card-all", OverviewFilterCard::AllActive, metrics.all_active, "layers", 0x2563EB),
            BentoCardSpec::new("ov-card-prog", OverviewFilterCard::InProgressOrAttention, metrics.in_progress_or_attention, "activity", 0x0D9488),
            BentoCardSpec::new("ov-card-nodue", OverviewFilterCard::NoDue, metrics.no_due, "clock", 0xEA580C).with_stale(metrics.stale_no_due),
            BentoCardSpec::new("ov-card-done", OverviewFilterCard::Completed, metrics.completed_in_range, "check-circle-2", 0x64748B),
        ];
        let right_specs = [
            BentoCardSpec::new("ov-card-overdue", OverviewFilterCard::Overdue, metrics.overdue, "circle-alert", 0xE11D48).overdue(),
            BentoCardSpec::new("ov-card-today", OverviewFilterCard::Today, metrics.today, "sun", pal.accent_hex),
            BentoCardSpec::new("ov-card-tomorrow", OverviewFilterCard::Tomorrow, metrics.tomorrow, "calendar", 0x0284C7),
            BentoCardSpec::new("ov-card-week", OverviewFilterCard::Within7Days, metrics.within_7d, "calendar", 0x16A34A),
            BentoCardSpec::new("ov-card-future", OverviewFilterCard::Future, metrics.future, "compass", 0x7C3AED),
        ];

        let left_panel = v_flex()
            .when(wide_single_row, |d| d.flex_grow(4.0).flex_basis(px(0.0)).min_w_0())
            .when(!wide_single_row, |d| d.w_full())
            .gap(spx(6.0))
            .child(
                h_dir().w_full().items_center().justify_between().child(
                    div()
                        .text_size(fpx(TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(list_theme.header_subtext)
                        .child(i18n::tr_zh("全局态势")),
                ),
            )
            .child(if ultra_narrow {
                v_flex()
                    .w_full()
                    .gap(spx(7.0))
                    .child(
                        h_dir().w_full().gap(spx(7.0))
                            .child(self.render_bento_metric_card(left_specs[0], list_theme, pal, cx))
                            .child(self.render_bento_metric_card(left_specs[1], list_theme, pal, cx)),
                    )
                    .child(
                        h_dir().w_full().gap(spx(7.0))
                            .child(self.render_bento_metric_card(left_specs[2], list_theme, pal, cx))
                            .child(self.render_bento_metric_card(left_specs[3], list_theme, pal, cx)),
                    )
                    .into_any_element()
            } else {
                h_dir()
                    .w_full()
                    .gap(spx(8.0))
                    .items_stretch()
                    .children(left_specs.into_iter().map(|s| self.render_bento_metric_card(s, list_theme, pal, cx)))
                    .into_any_element()
            });

        let planned_selected = self.overview_state.active_card == OverviewFilterCard::PlannedAll;
        let right_panel = v_flex()
            .when(wide_single_row, |d| d.flex_grow(5.0).flex_basis(px(0.0)).min_w_0())
            .when(!wide_single_row, |d| d.w_full())
            .gap(spx(6.0))
            .child(
                h_dir()
                    .w_full()
                    .items_center()
                    .justify_between()
                    .gap(spx(8.0))
                    .child(
                        h_dir()
                            .id("ov-card-planned-header")
                            .px(spx(8.0)).py(spx(2.0)).rounded(px(99.0)).gap(spx(5.0)).items_center().cursor_pointer()
                            .bg(if planned_selected { pal.accent_soft } else { pal.control_track })
                            .border_1()
                            .border_color(if planned_selected { pal.accent_border } else { pal.border_hairline })
                            .hover(move |s| s.bg(if planned_selected { pal.accent_soft } else { pal.wash_strong }))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.overview_state.select_card(OverviewFilterCard::PlannedAll);
                                cx.notify();
                            }))
                            .child(lucide_svg("calendar", 11.5).flex_shrink_0().text_color(
                                if planned_selected { pal.accent_text } else { pal.text_secondary },
                            ))
                            .child(
                                div().text_size(fpx(TYPE_CAPTION)).font_weight(FontWeight::SEMIBOLD)
                                    .text_color(if planned_selected { pal.accent_text } else { pal.text_primary })
                                    .child(i18n::tr_zh("已计划")),
                            )
                            .child(
                                div().text_size(fpx(TYPE_CAPTION)).font_weight(FontWeight::BOLD).tabular_nums()
                                    .text_color(if planned_selected { pal.accent_text } else { pal.text_secondary })
                                    .child(metrics.planned.to_string()),
                            ),
                    )
                    .when(!ultra_narrow, |row| {
                        row.child(
                            div().text_size(fpx(TYPE_CAPTION)).font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_muted).child(i18n::tr_zh("按到期日全覆盖")),
                        )
                    }),
            )
            .child(if ultra_narrow {
                v_flex()
                    .w_full()
                    .gap(spx(7.0))
                    .child(
                        h_dir().w_full().gap(spx(7.0))
                            .child(self.render_bento_metric_card(right_specs[0], list_theme, pal, cx))
                            .child(self.render_bento_metric_card(right_specs[1], list_theme, pal, cx))
                            .child(self.render_bento_metric_card(right_specs[2], list_theme, pal, cx)),
                    )
                    .child(
                        h_dir().w_full().gap(spx(7.0))
                            .child(self.render_bento_metric_card(right_specs[3], list_theme, pal, cx))
                            .child(self.render_bento_metric_card(right_specs[4], list_theme, pal, cx)),
                    )
                    .into_any_element()
            } else {
                h_dir()
                    .w_full()
                    .gap(spx(8.0))
                    .items_stretch()
                    .children(right_specs.into_iter().map(|s| self.render_bento_metric_card(s, list_theme, pal, cx)))
                    .into_any_element()
            });

        if wide_single_row {
            h_dir().w_full().px(pad_x).pt(spx(12.0)).pb(spx(10.0)).gap(spx(12.0)).items_stretch()
                .child(left_panel)
                .child(div().w(px(1.0)).my(spx(4.0)).flex_shrink_0().bg(pal.border_hairline))
                .child(right_panel)
                .into_any_element()
        } else {
            v_flex().w_full().px(pad_x).pt(spx(10.0)).pb(spx(8.0)).gap(spx(10.0))
                .child(left_panel)
                .child(right_panel)
                .into_any_element()
        }
    }

    /// 第二层：全新原生「待办汇总 (`LIST_OVERVIEW`)」世界级驾驶舱主内容区
    pub(super) fn render_overview_dashboard(
        &self,
        canvas_w: f32,
        use_drawer_nav: bool,
        list_theme: &ResolvedListTheme,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let today = Local::now().date_naive();
        let now_ms = now_unix_ms();
        let all_tasks = &self.store.database().tasks;
        let all_lists = &self.store.database().lists;
        let active_card = self.overview_state.active_card;
        let completed_range = self.overview_state.completed_range;
        let no_due_stale_only = self.overview_state.no_due_stale_only;
        let group_by = self.overview_state.group_by;

        let metrics = compute_overview_metrics(all_tasks, today, now_ms, completed_range);
        let filtered_tasks = filter_tasks_for_overview_card(
            all_tasks,
            active_card,
            completed_range,
            no_due_stale_only,
            today,
            now_ms,
        );

        let is_completed_card = active_card == OverviewFilterCard::Completed;
        let effective_group_by = if is_completed_card && group_by == OverviewGroupBy::ByWorkState {
            OverviewGroupBy::ByTime
        } else {
            group_by
        };

        let (groups, cleared_lists) = match effective_group_by {
            OverviewGroupBy::ByList => {
                build_list_accordion_groups(&filtered_tasks, all_lists, today, false, true, pal, "ov_list")
            }
            OverviewGroupBy::ByTime => (
                build_time_accordion_groups(&filtered_tasks, is_completed_card, today, pal),
                Vec::new(),
            ),
            OverviewGroupBy::ByWorkState => {
                (build_work_state_accordion_groups(&filtered_tasks, today, pal), Vec::new())
            }
        };

        let show_cleared_bar = active_card == OverviewFilterCard::AllActive
            && effective_group_by == OverviewGroupBy::ByList
            && !cleared_lists.is_empty();
        let pad_x = spx(if use_drawer_nav { 12.0 } else { 18.0 });
        let filtered_count_s = filtered_tasks.len().to_string();
        let active_title_s = active_card.label();
        let summary_text = if active_card == OverviewFilterCard::PlannedAll {
            i18n::tr_zh_fmt(
                "已计划 · 共 {{count}} 项，按 5 段完整时间轴展开",
                &[("count", filtered_count_s.as_str())],
            )
        } else {
            i18n::tr_zh_fmt(
                "{{title}} · 共 {{count}} 项",
                &[("title", active_title_s.as_ref()), ("count", filtered_count_s.as_str())],
            )
        };

        let all_group_keys: Vec<String> = groups.iter().map(|g| g.key.clone()).collect();
        let any_collapsed = all_group_keys
            .iter()
            .any(|k| self.overview_state.overview_collapsed.contains(k));

        let make_group_seg = |id: &'static str, target: OverviewGroupBy, label: SharedString, cx: &mut Context<Self>| {
            let sel = effective_group_by == target;
            div().id(id).h(px(23.0)).px(spx(8.5)).rounded(px(5.0)).flex().items_center().cursor_pointer()
                .bg(if sel { pal.control_active } else { gpui_kit::transparent_black() })
                .when(sel, |d| d.shadow(pill_shadows(pal.dark)))
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(if sel { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                .text_color(if sel { pal.text_primary } else { pal.text_secondary })
                .whitespace_nowrap()
                .on_click(cx.listener(move |this, _, _, cx| {
                    this.overview_state.group_by = target;
                    cx.notify();
                }))
                .child(label)
        };

        let toolbar = h_dir().w_full().px(pad_x).py(spx(6.0)).flex_wrap().items_center().justify_between().gap(spx(8.0))
            .child(
                h_dir().flex_wrap().items_center().gap(spx(8.0))
                    .child(
                        div().text_size(fpx(TYPE_CAPTION)).font_weight(FontWeight::SEMIBOLD)
                            .tabular_nums().text_color(pal.text_secondary).child(summary_text),
                    )
                    .when(is_completed_card, |row| {
                        let make_range_btn = |id: &'static str, r: CompletedRange, cx: &mut Context<Self>| {
                            let sel = completed_range == r;
                            div().id(id).h(px(22.0)).px(spx(8.0)).rounded(px(5.0)).flex().items_center().cursor_pointer()
                                .bg(if sel { pal.control_active } else { gpui_kit::transparent_black() })
                                .when(sel, |d| d.shadow(pill_shadows(pal.dark)))
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(if sel { FontWeight::SEMIBOLD } else { FontWeight::MEDIUM })
                                .text_color(if sel { pal.text_primary } else { pal.text_secondary })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    this.overview_state.completed_range = r;
                                    cx.notify();
                                }))
                                .child(r.label())
                        };
                        row.child(
                            h_dir().p(px(2.0)).rounded(px(R_CONTROL)).bg(pal.control_track)
                                .border_1().border_color(pal.border_hairline).gap(px(2.0))
                                .child(make_range_btn("ov-done-week", CompletedRange::ThisWeek, cx))
                                .child(make_range_btn("ov-done-month", CompletedRange::ThisMonth, cx))
                                .child(make_range_btn("ov-done-all", CompletedRange::All, cx)),
                        )
                    })
                    .when(active_card == OverviewFilterCard::NoDue && metrics.stale_no_due > 0, |row| {
                        let stale_s = metrics.stale_no_due.to_string();
                        let fg = if no_due_stale_only { pal.warning } else { pal.text_secondary };
                        row.child(
                            h_dir().id("ov-toggle-stale-only").h(px(24.0)).px(spx(8.5)).rounded(px(99.0))
                                .gap(spx(4.5)).items_center().cursor_pointer()
                                .bg(if no_due_stale_only { hex_alpha(0xEA580C, if pal.dark { 0x36 } else { 0x1A }) } else { pal.control_track })
                                .border_1()
                                .border_color(if no_due_stale_only { hex_alpha(0xEA580C, if pal.dark { 0x80 } else { 0x55 }) } else { pal.border_hairline })
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.overview_state.no_due_stale_only = !this.overview_state.no_due_stale_only;
                                    cx.notify();
                                }))
                                .child(lucide_svg("clock", 11.5).text_color(fg))
                                .child(
                                    div().text_size(fpx(TYPE_CAPTION)).font_weight(FontWeight::MEDIUM)
                                        .tabular_nums().text_color(fg)
                                        .child(i18n::tr_zh_fmt("仅看 >14 天未动 ({{count}})", &[("count", stale_s.as_str())])),
                                ),
                        )
                    }),
            )
            .child(
                h_dir().items_center().gap(spx(6.0))
                    .child(
                        h_dir().p(px(2.0)).rounded(px(R_CONTROL)).bg(pal.control_track)
                            .border_1().border_color(pal.border_hairline).gap(px(2.0))
                            .child(make_group_seg("ov-grp-list", OverviewGroupBy::ByList, i18n::tr_zh("按清单"), cx))
                            .child(make_group_seg(
                                "ov-grp-time",
                                OverviewGroupBy::ByTime,
                                if is_completed_card { i18n::tr_zh("按日期") } else { i18n::tr_zh("按时间") },
                                cx,
                            ))
                            .when(!is_completed_card, |seg| {
                                seg.child(make_group_seg("ov-grp-state", OverviewGroupBy::ByWorkState, i18n::tr_zh("按状态"), cx))
                            }),
                    )
                    .when(groups.len() > 1, |row| {
                        let keys_toggle = all_group_keys.clone();
                        row.child(
                            div().id("ov-collapse-expand-all").h(px(26.0)).px(spx(8.0)).rounded(px(R_CONTROL))
                                .flex().items_center().cursor_pointer().hover(|s| s.bg(pal.wash_strong))
                                .text_size(fpx(TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).text_color(pal.text_secondary)
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    for k in &keys_toggle {
                                        if any_collapsed {
                                            this.overview_state.overview_collapsed.remove(k);
                                        } else {
                                            this.overview_state.overview_collapsed.insert(k.clone());
                                        }
                                    }
                                    cx.notify();
                                }))
                                .child(if any_collapsed { i18n::tr_zh("展开全部") } else { i18n::tr_zh("收起全部") }),
                        )
                    }),
            );

        let cleared_count_s = cleared_lists.len().to_string();
        let show_cleared_open = self.overview_state.show_cleared_lists;

        v_flex().w_full().flex_shrink_0().pb(spx(18.0))
            .child(self.render_overview_bento_header(metrics, canvas_w, use_drawer_nav, list_theme, pal, cx))
            .child(div().px(pad_x).child(div().w_full().h(px(1.0)).bg(pal.divider)))
            .child(toolbar)
            .when(groups.is_empty(), |col| {
                col.child(
                    v_flex().w_full().items_center().justify_center().px(px(16.0)).py(spx(38.0)).gap(spx(8.0))
                        .child(
                            div().size(px(38.0)).rounded(px(R_CARD)).bg(pal.surface_elevated)
                                .border_1().border_color(pal.border_hairline).flex().items_center().justify_center()
                                .child(lucide_svg("check-circle-2", 18.0).text_color(pal.text_secondary)),
                        )
                        .child(
                            div().text_center().text_size(fpx(TYPE_SUBHEAD)).font_weight(FontWeight::SEMIBOLD)
                                .text_color(pal.text_primary).child(i18n::tr_zh("当前筛选下暂无匹配待办")),
                        )
                        .child(
                            div().text_center().text_size(fpx(TYPE_CAPTION)).font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_muted)
                                .child(i18n::tr_zh("点击上方其他指标卡查看全局待办，或点击清单快速录入")),
                        ),
                )
            })
            .children(groups.iter().map(|g| {
                let collapsed = self.overview_state.overview_collapsed.contains(&g.key);
                self.render_accordion_group_section(g, collapsed, use_drawer_nav, list_theme, pal, AccordionToggleScope::Overview, cx)
            }))
            .when(show_cleared_bar, |col| {
                col.child(
                    v_flex().w_full().px(pad_x).pt(spx(14.0)).gap(spx(8.0))
                        .child(
                            h_dir().id("ov-cleared-lists-toggle").px(spx(10.0)).py(spx(5.0)).rounded(px(TASK_CARD_RADIUS))
                                .bg(pal.surface_elevated).border_1().border_color(pal.border_hairline)
                                .hover(|s| s.bg(pal.wash_strong)).gap(spx(6.0)).items_center().cursor_pointer()
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.overview_state.show_cleared_lists = !this.overview_state.show_cleared_lists;
                                    cx.notify();
                                }))
                                .child(lucide_svg(if show_cleared_open { "chevron-down" } else { icon_chevron_forward() }, 12.5).text_color(pal.text_muted))
                                .child(lucide_svg("check-circle-2", 12.5).text_color(pal.success))
                                .child(
                                    div().text_size(fpx(TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).tabular_nums()
                                        .text_color(pal.text_secondary)
                                        .child(i18n::tr_zh_fmt("已清零清单 ({{count}})", &[("count", cleared_count_s.as_str())])),
                                ),
                        )
                        .when(show_cleared_open, |sec| {
                            sec.child(h_dir().w_full().flex_wrap().gap(spx(6.0)).children(
                                cleared_lists.iter().map(|cl| {
                                    let lid = cl.id.clone();
                                    h_dir().id(SharedString::from(format!("ov-cleared-{}", cl.id)))
                                        .px(spx(9.0)).py(spx(4.5)).rounded(px(99.0))
                                        .bg(list_theme.task_card_bg).border_1().border_color(list_theme.task_card_border)
                                        .hover(|s| s.bg(pal.wash_strong)).gap(spx(5.0)).items_center().cursor_pointer()
                                        .on_click(cx.listener(move |this, _, window, cx| {
                                            this.activate_view(lid.clone(), false, Some(window), cx);
                                        }))
                                        .child(div().size(px(6.0)).rounded(px(99.0)).bg(rgb(cl.dot_hex)))
                                        .child(div().text_size(fpx(TYPE_CAPTION)).font_weight(FontWeight::MEDIUM).text_color(pal.text_secondary).child(cl.name.clone()))
                                        .child(lucide_svg("arrow-up-right", 11.0).text_color(pal.text_muted))
                                }),
                            ))
                        }),
                )
            })
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use tools3000_todo_engine::{LedgerKind, TaskLedgerEntry};

    fn make_task(id: &str, list_id: &str, due_date: &str) -> TodoTask {
        TodoTask {
            id: id.to_string(),
            list_id: list_id.to_string(),
            title: format!("Task {id}"),
            note: String::new(),
            completed: false,
            important: false,
            in_my_day: false,
            my_day_date: String::new(),
            due_date: due_date.to_string(),
            reminder_at: String::new(),
            reminder_dismissed_at: String::new(),
            recurrence: Default::default(),
            recurrence_interval: 1,
            recurrence_weekdays: Vec::new(),
            assignee: String::new(),
            steps: Vec::new(),
            tags: Vec::new(),
            attached_path: String::new(),
            source_app: String::new(),
            created_at: 1_700_000_000_000,
            updated_at: 1_700_000_000_000,
            completed_at: None,
            position: String::new(),
            attachments: Vec::new(),
            work_state: WorkState::Todo,
            ledger: Vec::new(),
            last_report_summary: String::new(),
            last_report_actor: String::new(),
            last_report_at: 0,
        }
    }

    fn make_list(id: &str, name: &str, color: &str) -> TodoList {
        TodoList {
            id: id.to_string(),
            name: name.to_string(),
            color: color.to_string(),
            icon: "list".to_string(),
            created_at: 1_700_000_000_000,
            position: String::new(),
            theme_id: String::new(),
            sort_by: Default::default(),
            sort_asc: false,
            group_id: String::new(),
        }
    }

    fn local_noon_ms(y: i32, m: u32, d: u32) -> i64 {
        Local
            .with_ymd_and_hms(y, m, d, 12, 0, 0)
            .single()
            .expect("valid local noon")
            .timestamp_millis()
    }

    #[test]
    fn mece_closure_invariant_holds_across_all_active_buckets() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        let now_ms = local_noon_ms(2026, 12, 25);

        let mut done_task = make_task("done1", LIST_TASKS, "2026-12-20");
        done_task.completed = true;
        done_task.completed_at = Some(local_noon_ms(2026, 12, 24));

        let mut in_prog = make_task("t_prog", "l1", "2026-12-28");
        in_prog.work_state = WorkState::InProgress;

        let mut starred_no_due = make_task("t_star", "l1", "");
        starred_no_due.important = true;
        starred_no_due.updated_at = now_ms - 2 * MS_PER_DAY;

        let mut stale_no_due = make_task("t_stale", LIST_TASKS, "");
        stale_no_due.created_at = now_ms - 20 * MS_PER_DAY;
        stale_no_due.updated_at = now_ms - 15 * MS_PER_DAY;

        let tasks = vec![
            make_task("t_over1", "l1", "2026-12-20"),
            make_task("t_over2", "l2", "2026-12-24"),
            make_task("t_today", "l1", "2026-12-25"),
            make_task("t_tom", "l2", "2026-12-26"),
            in_prog,
            make_task("t_day6", "l1", "2026-12-31"),
            make_task("t_day7", "l1", "2027-01-01"),
            make_task("t_far", "l2", "2027-06-15"),
            starred_no_due,
            stale_no_due,
            done_task,
        ];

        let m = compute_overview_metrics(&tasks, today, now_ms, CompletedRange::ThisWeek);
        assert_eq!(m.overdue, 2);
        assert_eq!(m.today, 1);
        assert_eq!(m.tomorrow, 1);
        assert_eq!(m.within_7d, 2);
        assert_eq!(m.future, 2);
        assert_eq!(m.planned, 8);
        assert_eq!(m.no_due, 2);
        assert_eq!(m.stale_no_due, 1);
        assert_eq!(m.all_active, 10);
        assert_eq!(m.in_progress_or_attention, 2);
        assert_eq!(m.completed_total, 1);
        assert_eq!(m.completed_in_range, 1);

        assert_eq!(m.overdue + m.today + m.tomorrow + m.within_7d + m.future, m.planned);
        assert_eq!(m.planned + m.no_due, m.all_active);
    }

    #[test]
    fn cross_year_and_leap_year_due_date_boundaries_classify_precisely() {
        let dec29 = NaiveDate::from_ymd_opt(2026, 12, 29).unwrap();
        assert_eq!(classify_due_bucket("2026-12-28", dec29), DueTimeBucket::Overdue);
        assert_eq!(classify_due_bucket("2026-12-29", dec29), DueTimeBucket::Today);
        assert_eq!(classify_due_bucket("2026-12-30", dec29), DueTimeBucket::Tomorrow);
        assert_eq!(classify_due_bucket("2026-12-31", dec29), DueTimeBucket::Within7Days);
        assert_eq!(classify_due_bucket("2027-01-04", dec29), DueTimeBucket::Within7Days);
        assert_eq!(classify_due_bucket("2027-01-05", dec29), DueTimeBucket::Future);

        let leap_eve = NaiveDate::from_ymd_opt(2024, 2, 28).unwrap();
        assert_eq!(classify_due_bucket("2024-02-29", leap_eve), DueTimeBucket::Tomorrow);
        assert_eq!(classify_due_bucket("2024-03-01", leap_eve), DueTimeBucket::Within7Days);
        assert_eq!(classify_due_bucket("2024-03-05", leap_eve), DueTimeBucket::Within7Days);
        assert_eq!(classify_due_bucket("2024-03-06", leap_eve), DueTimeBucket::Future);
        assert_eq!(classify_due_bucket("", leap_eve), DueTimeBucket::NoDue);
        assert_eq!(classify_due_bucket("2026-02-30", leap_eve), DueTimeBucket::NoDue);
    }

    #[test]
    fn stale_no_due_detection_respects_14_day_threshold_and_ignores_planned_or_done() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        let now_ms = local_noon_ms(2026, 12, 25);

        let mut fresh = make_task("fresh", LIST_TASKS, "");
        fresh.updated_at = now_ms - 13 * MS_PER_DAY;
        assert!(!is_stale_no_due_task(&fresh, today, now_ms));

        let mut exact_14d = make_task("exact14", LIST_TASKS, "");
        exact_14d.created_at = now_ms - 30 * MS_PER_DAY;
        exact_14d.updated_at = now_ms - 14 * MS_PER_DAY;
        assert!(is_stale_no_due_task(&exact_14d, today, now_ms));

        let mut planned_old = make_task("planned_old", LIST_TASKS, "2027-02-01");
        planned_old.updated_at = now_ms - 40 * MS_PER_DAY;
        assert!(!is_stale_no_due_task(&planned_old, today, now_ms));

        let mut done_old = make_task("done_old", LIST_TASKS, "");
        done_old.completed = true;
        done_old.updated_at = now_ms - 40 * MS_PER_DAY;
        assert!(!is_stale_no_due_task(&done_old, today, now_ms));

        let filtered_stale = filter_tasks_for_overview_card(
            &[fresh, exact_14d, planned_old, done_old],
            OverviewFilterCard::NoDue,
            CompletedRange::ThisWeek,
            true,
            today,
            now_ms,
        );
        assert_eq!(filtered_stale.len(), 1);
        assert_eq!(filtered_stale[0].id, "exact14");
    }

    #[test]
    fn completed_range_slicing_separates_week_month_and_all_accurately() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        let now_ms = local_noon_ms(2026, 12, 25);

        let mut t_today = make_task("d_today", LIST_TASKS, "");
        t_today.completed = true;
        t_today.completed_at = Some(local_noon_ms(2026, 12, 25));

        let mut t_mon = make_task("d_mon", LIST_TASKS, "");
        t_mon.completed = true;
        t_mon.completed_at = Some(local_noon_ms(2026, 12, 21));

        let mut t_prev_sun = make_task("d_prev_sun", LIST_TASKS, "");
        t_prev_sun.completed = true;
        t_prev_sun.completed_at = Some(local_noon_ms(2026, 12, 20));

        let mut t_last_month = make_task("d_nov", LIST_TASKS, "");
        t_last_month.completed = true;
        t_last_month.completed_at = Some(local_noon_ms(2026, 11, 28));

        let tasks = vec![t_today, t_mon, t_prev_sun, t_last_month];
        let week = filter_tasks_for_overview_card(&tasks, OverviewFilterCard::Completed, CompletedRange::ThisWeek, false, today, now_ms);
        let month = filter_tasks_for_overview_card(&tasks, OverviewFilterCard::Completed, CompletedRange::ThisMonth, false, today, now_ms);
        let all = filter_tasks_for_overview_card(&tasks, OverviewFilterCard::Completed, CompletedRange::All, false, today, now_ms);
        assert_eq!(week.len(), 2);
        assert_eq!(month.len(), 3);
        assert_eq!(all.len(), 4);

        let pal = GpuiPalette::from_tokens(false, "blue");
        let done_groups = build_time_accordion_groups(&all, true, today, pal);
        let keys: Vec<&str> = done_groups.iter().map(|g| g.key.as_str()).collect();
        assert_eq!(keys, vec!["ov_done_today", "ov_done_this_week", "ov_done_this_month", "ov_done_earlier"]);
    }

    #[test]
    fn list_grouping_sorts_actionable_order_and_separates_cleared_lists() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        let pal = GpuiPalette::from_tokens(false, "blue");
        let lists = vec![
            make_list("l_chen", "陈总", "blue"),
            make_list("l_cost", "成本Addon", "green"),
            make_list("l_cleared", "已交付老客户", "slate"),
        ];

        let mut t_nodue_plain = make_task("t1", "l_chen", "");
        t_nodue_plain.created_at = 100;
        let mut t_nodue_imp = make_task("t2", "l_chen", "");
        t_nodue_imp.important = true;
        t_nodue_imp.created_at = 50;
        let t_future = make_task("t3", "l_chen", "2027-01-10");
        let t_overdue = make_task("t4", "l_cost", "2026-12-22");
        let t_inbox = make_task("t5", LIST_TASKS, "2026-12-25");

        let (groups, cleared) = build_list_accordion_groups(
            &[t_nodue_plain, t_nodue_imp, t_future, t_overdue, t_inbox],
            &lists,
            today,
            false,
            true,
            pal,
            "ov_list",
        );

        assert_eq!(cleared.len(), 1);
        assert_eq!(cleared[0].id, "l_cleared");
        assert_eq!(groups.len(), 3);
        assert_eq!(groups[0].title, "成本Addon");
        assert_eq!(groups[0].overdue_count, 1);
        assert_eq!(groups[1].target_list_id.as_deref(), Some(LIST_TASKS));
        assert_eq!(groups[2].title, "陈总");
        let chen_ids: Vec<&str> = groups[2].tasks.iter().map(|t| t.id.as_str()).collect();
        assert_eq!(chen_ids, vec!["t3", "t2", "t1"]);
    }

    #[test]
    fn planned_timeline_grouping_hides_empty_segments_and_preserves_5_segment_order() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        let pal = GpuiPalette::from_tokens(true, "blue");
        let tasks = vec![
            make_task("f1", "l1", "2027-02-01"),
            make_task("t1", "l1", "2026-12-25"),
            make_task("w1", "l1", "2026-12-29"),
            make_task("n1", "l1", ""),
        ];
        let groups = build_planned_timeline_groups(&tasks, today, false, pal);
        let keys: Vec<&str> = groups.iter().map(|g| g.key.as_str()).collect();
        assert_eq!(keys, vec!["planned_today", "planned_within_7d", "planned_future"]);
    }

    #[test]
    fn work_state_grouping_buckets_blocked_review_progress_important_and_todo() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        let pal = GpuiPalette::from_tokens(false, "blue");

        let mut t_blocked = make_task("b1", "l1", "");
        t_blocked.work_state = WorkState::Blocked;
        t_blocked.ledger.push(TaskLedgerEntry {
            id: "e1".into(),
            kind: LedgerKind::Error,
            summary: "接口超时".into(),
            resolved: false,
            ..Default::default()
        });
        let mut t_review = make_task("r1", "l1", "");
        t_review.work_state = WorkState::ReadyForReview;
        let mut t_prog = make_task("p1", "l1", "");
        t_prog.work_state = WorkState::InProgress;
        let mut t_imp = make_task("i1", "l1", "");
        t_imp.important = true;
        let t_todo = make_task("td1", "l1", "");

        let groups = build_work_state_accordion_groups(&[t_todo, t_imp, t_prog, t_review, t_blocked], today, pal);
        let keys: Vec<&str> = groups.iter().map(|g| g.key.as_str()).collect();
        assert_eq!(keys, vec!["ov_ws_blocked", "ov_ws_review", "ov_ws_progress", "ov_ws_important", "ov_ws_todo"]);
    }

    #[test]
    fn cross_list_view_detection_matches_all_smart_views_and_hides_in_single_list() {
        for view in [
            LIST_MY_DAY,
            LIST_IMPORTANT,
            LIST_ATTENTION,
            LIST_PLANNED,
            LIST_ASSIGNED,
            LIST_ALL,
            LIST_COMPLETED,
            LIST_OVERVIEW,
        ] {
            assert!(is_cross_list_view(view, ""), "expected cross-list for {view}");
        }
        assert!(!is_cross_list_view(LIST_TASKS, ""));
        assert!(!is_cross_list_view("list_customer_chen", ""));
        assert!(is_cross_list_view("list_customer_chen", "合同"));
        assert!(is_cross_list_view(LIST_TASKS, "预算"));
    }

    #[test]
    fn overview_state_card_selection_assigns_smart_default_grouping_and_resets_stale_filter() {
        let mut st = TodoOverviewState::default();
        assert_eq!(st.active_card, OverviewFilterCard::AllActive);
        assert_eq!(st.group_by, OverviewGroupBy::ByList);

        st.select_card(OverviewFilterCard::NoDue);
        st.no_due_stale_only = true;
        assert_eq!(st.group_by, OverviewGroupBy::ByList);

        st.select_card(OverviewFilterCard::PlannedAll);
        assert_eq!(st.group_by, OverviewGroupBy::ByTime);
        assert!(!st.no_due_stale_only);

        st.select_card(OverviewFilterCard::Completed);
        assert_eq!(st.group_by, OverviewGroupBy::ByTime);
    }

    #[test]
    fn due_date_semantic_color_distinguishes_within_7d_from_future_in_light_and_dark() {
        let today = NaiveDate::from_ymd_opt(2026, 12, 25).unwrap();
        for dark in [false, true] {
            let pal = GpuiPalette::from_tokens(dark, "blue");
            let c_week = due_date_semantic_color("2026-12-29", DueUrgency::Upcoming, today, pal);
            let c_future = due_date_semantic_color("2027-01-15", DueUrgency::Upcoming, today, pal);
            let c_over = due_date_semantic_color("2026-12-20", DueUrgency::Overdue, today, pal);
            assert_eq!(c_week, pal.success);
            assert_eq!(c_over, pal.danger);
            assert_ne!(c_week, c_future);
        }
    }
}
