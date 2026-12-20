// ─────────────────────────────────────────────────────────────────────────────
// todo_store/queries.rs — 待办只读查询、短前缀解析、统计汇总与导出/JSON 投影
// ─────────────────────────────────────────────────────────────────────────────

use super::datetime::truncate_single_line;
use super::types::{
    GroupSummary, ListSummary, RecurrenceRule, SmartCounts, TaskQueryFilter, TaskQueryResult,
    TaskStatusFilter, TodoList, TodoListGroup, TodoSortBy, TodoStats, TodoStoreError, TodoTask,
    LIST_ALL, LIST_ASSIGNED, LIST_ATTENTION, LIST_COMPLETED, LIST_IMPORTANT, LIST_MY_DAY,
    LIST_PLANNED, LIST_TASKS,
};
use super::wal::CliTodoStore;
use crate::constants::{TODO_MAX_LIST_LIMIT, TODO_NOTE_PREVIEW_CHARS};
use crate::json::JsonValue;

impl CliTodoStore {
    pub fn list_display_name(&self, list_id: &str) -> String {
        match list_id {
            LIST_MY_DAY => "My Day".into(),
            LIST_IMPORTANT => "Important".into(),
            LIST_PLANNED => "Planned".into(),
            LIST_ASSIGNED => "Assigned".into(),
            LIST_ALL => "All".into(),
            LIST_TASKS => "Tasks".into(),
            LIST_COMPLETED => "Completed".into(),
            LIST_ATTENTION => "Attention".into(),
            custom => self
                .db
                .lists
                .iter()
                .find(|l| l.id == custom)
                .map(|l| l.name.clone())
                .unwrap_or_else(|| custom.to_string()),
        }
    }

    pub fn smart_counts(&self) -> SmartCounts {
        let mut counts = SmartCounts::default();
        for t in &self.db.tasks {
            if t.completed {
                counts.completed += 1;
                continue;
            }
            counts.all_active += 1;
            if t.in_my_day {
                counts.my_day += 1;
            }
            if t.important {
                counts.important += 1;
            }
            if !t.due_date.trim().is_empty() {
                counts.planned += 1;
            }
            if !t.assignee.trim().is_empty() {
                counts.assigned += 1;
            }
            if t.list_id == LIST_TASKS {
                counts.tasks_inbox += 1;
            }
            if t.needs_attention() {
                counts.attention += 1;
            }
        }
        counts
    }

    pub fn group_display_name(&self, group_id: &str) -> String {
        if group_id.trim().is_empty() {
            return String::new();
        }
        self.db
            .groups
            .iter()
            .find(|g| g.id == group_id)
            .map(|g| g.name.clone())
            .unwrap_or_default()
    }

    pub fn lists_summary(&self) -> Vec<ListSummary> {
        self.db
            .lists
            .iter()
            .map(|l| {
                let mut open_count = 0usize;
                let mut completed_count = 0usize;
                for t in &self.db.tasks {
                    if t.list_id == l.id {
                        if t.completed {
                            completed_count += 1;
                        } else {
                            open_count += 1;
                        }
                    }
                }
                ListSummary {
                    list: l.clone(),
                    open_count,
                    completed_count,
                    total_count: open_count + completed_count,
                }
            })
            .collect()
    }

    pub fn groups_summary(&self) -> Vec<GroupSummary> {
        let all_lists = self.lists_summary();
        self.db
            .groups
            .iter()
            .map(|g| {
                let members: Vec<ListSummary> = all_lists
                    .iter()
                    .filter(|ls| ls.list.group_id == g.id)
                    .cloned()
                    .collect();
                let open_task_count = members.iter().map(|m| m.open_count).sum();
                let total_task_count = members.iter().map(|m| m.total_count).sum();
                GroupSummary {
                    group: g.clone(),
                    lists: members,
                    open_task_count,
                    total_task_count,
                }
            })
            .collect()
    }

    pub fn stats(&self) -> TodoStats {
        let smart_counts = self.smart_counts();
        let mut steps_total = 0usize;
        let mut steps_done = 0usize;
        for t in &self.db.tasks {
            steps_total += t.steps.len();
            steps_done += t.steps_done_count();
        }
        TodoStats {
            tasks_total: smart_counts.all_active + smart_counts.completed,
            tasks_open: smart_counts.all_active,
            tasks_completed: smart_counts.completed,
            groups_count: self.db.groups.len(),
            lists_count: self.db.lists.len(),
            smart_counts,
            steps_total,
            steps_done,
        }
    }

    pub(super) fn resolve_group(&self, raw: &str) -> Result<&TodoListGroup, TodoStoreError> {
        let q = raw.trim();
        if q.is_empty() {
            return Err(TodoStoreError::InvalidInput(
                "group id or name cannot be empty".into(),
            ));
        }
        if let Some(g) = self.db.groups.iter().find(|g| g.id == q) {
            return Ok(g);
        }
        let lower = q.to_ascii_lowercase();
        let by_name: Vec<&TodoListGroup> = self
            .db
            .groups
            .iter()
            .filter(|g| g.name.trim().eq_ignore_ascii_case(&lower))
            .collect();
        if by_name.len() == 1 {
            return Ok(by_name[0]);
        }
        if by_name.len() > 1 {
            return Err(TodoStoreError::Ambiguous {
                kind: "group name",
                input: q.to_string(),
                candidates: by_name
                    .into_iter()
                    .map(|g| (g.id.clone(), g.name.clone()))
                    .collect(),
            });
        }
        let by_prefix: Vec<&TodoListGroup> = self
            .db
            .groups
            .iter()
            .filter(|g| g.id.to_ascii_lowercase().starts_with(&lower))
            .collect();
        match by_prefix.len() {
            0 => Err(TodoStoreError::NotFound(format!(
                "group not found: '{}' (run 'tools3000-cli todo groups' to inspect groups)",
                q
            ))),
            1 => Ok(by_prefix[0]),
            _ => Err(TodoStoreError::Ambiguous {
                kind: "group id",
                input: q.to_string(),
                candidates: by_prefix
                    .into_iter()
                    .map(|g| (g.id.clone(), g.name.clone()))
                    .collect(),
            }),
        }
    }

    pub fn resolve_task_id(&self, id_or_prefix: &str) -> Result<String, TodoStoreError> {
        let query = id_or_prefix.trim();
        if query.is_empty() {
            return Err(TodoStoreError::InvalidInput("task id cannot be empty".into()));
        }
        // 1. 精确匹配优先
        if let Some(t) = self.db.tasks.iter().find(|t| t.id == query) {
            return Ok(t.id.clone());
        }
        let lower = query.to_ascii_lowercase();
        if let Some(t) = self
            .db
            .tasks
            .iter()
            .find(|t| t.id.eq_ignore_ascii_case(&lower))
        {
            return Ok(t.id.clone());
        }
        // 2. 唯一短前缀匹配
        let matches: Vec<(String, String)> = self
            .db
            .tasks
            .iter()
            .filter(|t| t.id.to_ascii_lowercase().starts_with(&lower))
            .map(|t| (t.id.clone(), t.title.clone()))
            .collect();
        match matches.len() {
            0 => Err(TodoStoreError::NotFound(format!(
                "task not found: '{}'",
                query
            ))),
            1 => Ok(matches[0].0.clone()),
            _ => Err(TodoStoreError::Ambiguous {
                kind: "task id",
                input: query.to_string(),
                candidates: matches,
            }),
        }
    }

    pub(super) fn resolve_custom_list(&self, raw: &str) -> Result<&TodoList, TodoStoreError> {
        let q = raw.trim();
        let lower = q.to_ascii_lowercase();
        // 1. ID 精确匹配
        if let Some(l) = self.db.lists.iter().find(|l| l.id == q) {
            return Ok(l);
        }
        // 2. 名称精确匹配（忽略大小写）
        let by_name: Vec<&TodoList> = self
            .db
            .lists
            .iter()
            .filter(|l| l.name.trim().eq_ignore_ascii_case(&lower))
            .collect();
        if by_name.len() == 1 {
            return Ok(by_name[0]);
        }
        if by_name.len() > 1 {
            return Err(TodoStoreError::Ambiguous {
                kind: "list name",
                input: q.to_string(),
                candidates: by_name
                    .into_iter()
                    .map(|l| (l.id.clone(), l.name.clone()))
                    .collect(),
            });
        }
        // 3. ID 唯一短前缀匹配
        let by_prefix: Vec<&TodoList> = self
            .db
            .lists
            .iter()
            .filter(|l| l.id.to_ascii_lowercase().starts_with(&lower))
            .collect();
        match by_prefix.len() {
            0 => Err(TodoStoreError::NotFound(format!(
                "list not found: '{}' (run 'tools3000-cli todo lists' to inspect lists)",
                q
            ))),
            1 => Ok(by_prefix[0]),
            _ => Err(TodoStoreError::Ambiguous {
                kind: "list id",
                input: q.to_string(),
                candidates: by_prefix
                    .into_iter()
                    .map(|l| (l.id.clone(), l.name.clone()))
                    .collect(),
            }),
        }
    }

    fn resolve_view_id(&self, raw: &str) -> Result<(String, String), TodoStoreError> {
        let q = raw.trim();
        if q.is_empty() {
            return Ok((LIST_ALL.to_string(), "All".to_string()));
        }
        match q.to_ascii_lowercase().as_str() {
            "my_day" | "myday" => Ok((LIST_MY_DAY.into(), "My Day".into())),
            "important" => Ok((LIST_IMPORTANT.into(), "Important".into())),
            "planned" => Ok((LIST_PLANNED.into(), "Planned".into())),
            "assigned" | "delegated" => Ok((LIST_ASSIGNED.into(), "Assigned".into())),
            "all" => Ok((LIST_ALL.into(), "All".into())),
            "tasks" | "inbox" => Ok((LIST_TASKS.into(), "Tasks".into())),
            "completed" => Ok((LIST_COMPLETED.into(), "Completed".into())),
            "attention" | "alerts" | "blocked" | "issues" => {
                Ok((LIST_ATTENTION.into(), "Attention".into()))
            }
            _ => {
                let list = self.resolve_custom_list(q)?;
                Ok((list.id.clone(), list.name.clone()))
            }
        }
    }

    fn get_view_sort(&self, view_id: &str) -> (TodoSortBy, bool) {
        if let Some(list) = self.db.lists.iter().find(|l| l.id == view_id) {
            return (list.sort_by, list.sort_asc);
        }
        self.db
            .view_prefs
            .get(view_id)
            .map(|p| (p.sort_by, p.sort_asc))
            .unwrap_or((TodoSortBy::Default, false))
    }

    pub fn query_tasks(&self, filter: &TaskQueryFilter) -> Result<TaskQueryResult, TodoStoreError> {
        let (view_id, view_name) = self.resolve_view_id(&filter.view)?;
        let query_lower = filter
            .query
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase());
        let tag_lower = filter
            .tag
            .as_deref()
            .map(str::trim)
            .map(|s| s.strip_prefix('#').unwrap_or(s))
            .filter(|s| !s.is_empty())
            .map(|s| s.to_ascii_lowercase());

        let mut matched: Vec<TodoTask> = self
            .db
            .tasks
            .iter()
            .filter(|t| {
                let in_view = match view_id.as_str() {
                    LIST_MY_DAY => t.in_my_day,
                    LIST_IMPORTANT => t.important,
                    LIST_PLANNED => !t.due_date.trim().is_empty(),
                    LIST_ASSIGNED => !t.assignee.trim().is_empty(),
                    LIST_ALL => true,
                    LIST_COMPLETED => t.completed,
                    LIST_ATTENTION => t.needs_attention(),
                    LIST_TASKS => t.list_id == LIST_TASKS,
                    custom => t.list_id == custom,
                };
                if !in_view {
                    return false;
                }
                let status_ok = match filter.status {
                    TaskStatusFilter::Open => !t.completed,
                    TaskStatusFilter::Done => t.completed,
                    TaskStatusFilter::All => true,
                };
                if !status_ok {
                    return false;
                }
                if let Some(ws) = filter.work_state {
                    if t.work_state != ws {
                        return false;
                    }
                }
                if let Some(ref tag_q) = tag_lower {
                    if !t.tags.iter().any(|tg| tg.eq_ignore_ascii_case(tag_q)) {
                        return false;
                    }
                }
                if let Some(ref q) = query_lower {
                    let hit = t.title.to_ascii_lowercase().contains(q)
                        || t.note.to_ascii_lowercase().contains(q)
                        || t.assignee.to_ascii_lowercase().contains(q)
                        || t.last_report_summary.to_ascii_lowercase().contains(q)
                        || t.last_report_actor.to_ascii_lowercase().contains(q)
                        || t.tags.iter().any(|tg| tg.to_ascii_lowercase().contains(q))
                        || t.steps.iter().any(|s| {
                            s.title.to_ascii_lowercase().contains(q)
                                || s.status_summary.to_ascii_lowercase().contains(q)
                        })
                        || t.ledger.iter().any(|e| {
                            e.summary.to_ascii_lowercase().contains(q)
                                || e.detail.to_ascii_lowercase().contains(q)
                                || e.actor.to_ascii_lowercase().contains(q)
                                || e.step_title_snapshot.to_ascii_lowercase().contains(q)
                        })
                        || t.attachments
                            .iter()
                            .any(|a| a.name.to_ascii_lowercase().contains(q));
                    if !hit {
                        return false;
                    }
                }
                true
            })
            .cloned()
            .collect();

        let (sort_by, sort_asc) = if query_lower.is_none() {
            self.get_view_sort(&view_id)
        } else {
            (TodoSortBy::Default, false)
        };
        let planned_mode = view_id == LIST_PLANNED && query_lower.is_none();
        let attention_mode = view_id == LIST_ATTENTION && query_lower.is_none();

        matched.sort_by(|a, b| {
            let cmp_pos_desc = || {
                a.position
                    .is_empty()
                    .cmp(&b.position.is_empty())
                    .then_with(|| b.position.cmp(&a.position))
            };
            let base_completed = a.completed.cmp(&b.completed);
            if base_completed != std::cmp::Ordering::Equal {
                return base_completed;
            }
            if a.completed && sort_by == TodoSortBy::Default {
                return b
                    .completed_at
                    .cmp(&a.completed_at)
                    .then_with(cmp_pos_desc)
                    .then_with(|| b.created_at.cmp(&a.created_at));
            }
            let primary = match sort_by {
                TodoSortBy::Default => {
                    if attention_mode {
                        b.attention_priority()
                            .cmp(&a.attention_priority())
                            .then_with(|| b.last_report_at.cmp(&a.last_report_at))
                            .then_with(|| b.important.cmp(&a.important))
                            .then_with(cmp_pos_desc)
                            .then_with(|| b.created_at.cmp(&a.created_at))
                    } else if planned_mode {
                        a.due_date
                            .is_empty()
                            .cmp(&b.due_date.is_empty())
                            .then_with(|| a.due_date.cmp(&b.due_date))
                            .then_with(|| b.important.cmp(&a.important))
                            .then_with(cmp_pos_desc)
                            .then_with(|| b.created_at.cmp(&a.created_at))
                    } else {
                        b.important
                            .cmp(&a.important)
                            .then_with(cmp_pos_desc)
                            .then_with(|| b.created_at.cmp(&a.created_at))
                    }
                }
                TodoSortBy::Importance => {
                    let ord = b.important.cmp(&a.important);
                    if sort_asc { ord.reverse() } else { ord }
                }
                TodoSortBy::DueDate => {
                    let empty_ord = a.due_date.is_empty().cmp(&b.due_date.is_empty());
                    if empty_ord != std::cmp::Ordering::Equal {
                        empty_ord
                    } else {
                        let ord = a.due_date.cmp(&b.due_date);
                        if sort_asc { ord } else { ord.reverse() }
                    }
                }
                TodoSortBy::MyDay => {
                    let ord = b.in_my_day.cmp(&a.in_my_day);
                    if sort_asc { ord.reverse() } else { ord }
                }
                TodoSortBy::Alphabetical => {
                    let ord = a
                        .title
                        .to_ascii_lowercase()
                        .cmp(&b.title.to_ascii_lowercase());
                    if sort_asc { ord } else { ord.reverse() }
                }
                TodoSortBy::CreatedAt => {
                    let ord = a.created_at.cmp(&b.created_at);
                    if sort_asc { ord } else { ord.reverse() }
                }
            };
            primary
                .then_with(cmp_pos_desc)
                .then_with(|| b.created_at.cmp(&a.created_at))
        });

        let total_matched = matched.len();
        let cap = filter.limit.clamp(1, TODO_MAX_LIST_LIMIT);
        let truncated = total_matched > cap;
        matched.truncate(cap);

        Ok(TaskQueryResult {
            view_id,
            view_name,
            total_matched,
            truncated,
            tasks: matched,
        })
    }

    pub fn get_task_by_ref(&self, id_ref: &str) -> Result<TodoTask, TodoStoreError> {
        let resolved_id = self.resolve_task_id(id_ref)?;
        self.db
            .tasks
            .iter()
            .find(|t| t.id == resolved_id)
            .cloned()
            .ok_or_else(|| TodoStoreError::NotFound(format!("task not found: '{}'", id_ref)))
    }

    /// 导出全部或指定视图待办为标准 Markdown（0 Emoji，与 todo_engine::export_to_markdown 风格兼容）
    pub fn export_markdown(&self, view: Option<&str>) -> Result<(String, usize), TodoStoreError> {
        let mut out = String::new();
        out.push_str("# Tools3000 To Do Export\n\n");

        match view.map(str::trim).filter(|s| !s.is_empty()) {
            None => {
                let mut total = 0usize;
                // 1. 默认收集箱 (Tasks)
                let inbox: Vec<&TodoTask> = self
                    .db
                    .tasks
                    .iter()
                    .filter(|t| t.list_id == LIST_TASKS || !self.db.lists.iter().any(|l| l.id == t.list_id))
                    .collect();
                if !inbox.is_empty() {
                    out.push_str("## Tasks\n\n");
                    for t in inbox {
                        append_markdown_task(&mut out, t);
                        total += 1;
                    }
                    out.push('\n');
                }
                // 2. 各自定义清单（附所属分组说明）
                for list in &self.db.lists {
                    let group_suffix = if list.group_id.trim().is_empty() {
                        String::new()
                    } else {
                        let gname = self.group_display_name(&list.group_id);
                        if gname.is_empty() {
                            String::new()
                        } else {
                            format!(" [group: {gname}]")
                        }
                    };
                    out.push_str(&format!("## {}{}\n\n", list.name, group_suffix));
                    let list_tasks: Vec<&TodoTask> = self
                        .db
                        .tasks
                        .iter()
                        .filter(|t| t.list_id == list.id)
                        .collect();
                    if list_tasks.is_empty() {
                        out.push_str("_No tasks_\n\n");
                    } else {
                        for t in list_tasks {
                            append_markdown_task(&mut out, t);
                            total += 1;
                        }
                        out.push('\n');
                    }
                }
                Ok((out, total))
            }
            Some(view_raw) => {
                let res = self.query_tasks(&TaskQueryFilter {
                    view: view_raw.to_string(),
                    status: TaskStatusFilter::All,
                    work_state: None,
                    tag: None,
                    query: None,
                    limit: TODO_MAX_LIST_LIMIT,
                })?;
                out.push_str(&format!("## {}\n\n", res.view_name));
                if res.tasks.is_empty() {
                    out.push_str("_No tasks_\n");
                } else {
                    for t in &res.tasks {
                        append_markdown_task(&mut out, t);
                    }
                }
                let cnt = res.tasks.len();
                Ok((out, cnt))
            }
        }
    }

    /// 导出全部或指定视图待办为规范 JSON（整库导出 100% 兼容 TodoDatabase 快照格式）
    pub fn export_json(&self, view: Option<&str>) -> Result<(String, usize), TodoStoreError> {
        match view.map(str::trim).filter(|s| !s.is_empty()) {
            None => {
                let mut text = self.db.to_json().to_json_pretty();
                text.push('\n');
                Ok((text, self.db.tasks.len()))
            }
            Some(view_raw) => {
                let res = self.query_tasks(&TaskQueryFilter {
                    view: view_raw.to_string(),
                    status: TaskStatusFilter::All,
                    work_state: None,
                    tag: None,
                    query: None,
                    limit: TODO_MAX_LIST_LIMIT,
                })?;
                let items: Vec<JsonValue> = res
                    .tasks
                    .iter()
                    .map(|t| self.task_detail_to_json(t))
                    .collect();
                let mut root = JsonValue::object();
                root.insert("view_id", JsonValue::String(res.view_id));
                root.insert("view_name", JsonValue::String(res.view_name));
                root.insert("count", JsonValue::Int(res.tasks.len() as i64));
                root.insert("tasks", JsonValue::Array(items));
                let mut text = root.to_json_pretty();
                text.push('\n');
                Ok((text, res.tasks.len()))
            }
        }
    }

    /// 供 JSON 列表展示的精简摘要对象
    pub fn task_summary_to_json(&self, task: &TodoTask) -> JsonValue {
        let mut obj = JsonValue::object();
        obj.insert("id", JsonValue::String(task.id.clone()));
        obj.insert("title", JsonValue::String(task.title.clone()));
        obj.insert("completed", JsonValue::Bool(task.completed));
        obj.insert("important", JsonValue::Bool(task.important));
        obj.insert("in_my_day", JsonValue::Bool(task.in_my_day));
        obj.insert("list_id", JsonValue::String(task.list_id.clone()));
        obj.insert(
            "list_name",
            JsonValue::String(self.list_display_name(&task.list_id)),
        );
        obj.insert("due_date", JsonValue::String(task.due_date.clone()));
        obj.insert("reminder_at", JsonValue::String(task.reminder_at.clone()));
        obj.insert(
            "recurrence",
            JsonValue::String(task.recurrence.as_str().to_string()),
        );
        obj.insert("assignee", JsonValue::String(task.assignee.clone()));
        obj.insert(
            "tags",
            JsonValue::Array(
                task.tags
                    .iter()
                    .map(|t| JsonValue::String(t.clone()))
                    .collect(),
            ),
        );
        obj.insert("steps_done", JsonValue::Int(task.steps_done_count() as i64));
        obj.insert("steps_total", JsonValue::Int(task.steps.len() as i64));
        obj.insert(
            "work_state",
            JsonValue::String(task.work_state.as_str().to_string()),
        );
        obj.insert(
            "unresolved_errors",
            JsonValue::Int(task.unresolved_error_count() as i64),
        );
        obj.insert(
            "unresolved_pending",
            JsonValue::Int(task.unresolved_pending_count() as i64),
        );
        obj.insert("ledger_count", JsonValue::Int(task.ledger.len() as i64));
        obj.insert(
            "last_report_summary",
            JsonValue::String(task.last_report_summary.clone()),
        );
        obj.insert(
            "last_report_actor",
            JsonValue::String(task.last_report_actor.clone()),
        );
        obj.insert("last_report_at", JsonValue::Int(task.last_report_at));
        obj.insert(
            "note_preview",
            JsonValue::String(truncate_single_line(&task.note, TODO_NOTE_PREVIEW_CHARS)),
        );
        obj.insert("created_at", JsonValue::Int(task.created_at));
        obj.insert("updated_at", JsonValue::Int(task.updated_at));
        obj.insert(
            "completed_at",
            match task.completed_at {
                Some(ts) => JsonValue::Int(ts),
                None => JsonValue::Null,
            },
        );
        obj
    }

    /// 供 JSON 详情展示的完整任务对象（steps 附带 1-based index）
    pub fn task_detail_to_json(&self, task: &TodoTask) -> JsonValue {
        let mut obj = task.to_json();
        obj.insert(
            "list_name",
            JsonValue::String(self.list_display_name(&task.list_id)),
        );
        obj.insert("steps_done", JsonValue::Int(task.steps_done_count() as i64));
        obj.insert("steps_total", JsonValue::Int(task.steps.len() as i64));
        obj.insert(
            "unresolved_errors",
            JsonValue::Int(task.unresolved_error_count() as i64),
        );
        obj.insert(
            "unresolved_pending",
            JsonValue::Int(task.unresolved_pending_count() as i64),
        );
        let indexed_steps: Vec<JsonValue> = task
            .steps
            .iter()
            .enumerate()
            .map(|(i, s)| {
                let mut so = JsonValue::object();
                so.insert("index", JsonValue::Int((i + 1) as i64));
                so.insert("id", JsonValue::String(s.id.clone()));
                so.insert("title", JsonValue::String(s.title.clone()));
                so.insert("completed", JsonValue::Bool(s.completed));
                so.insert("status", JsonValue::String(s.status.as_str().to_string()));
                so.insert(
                    "status_summary",
                    JsonValue::String(s.status_summary.clone()),
                );
                so.insert("updated_at", JsonValue::Int(s.updated_at));
                so
            })
            .collect();
        obj.insert("steps", JsonValue::Array(indexed_steps));
        obj
    }
}

fn append_markdown_task(out: &mut String, task: &TodoTask) {
    let check = if task.completed { "x" } else { " " };
    let title_single = task.title.replace('\n', " / ");
    out.push_str(&format!("- [{}] {}", check, title_single));
    if task.important {
        out.push_str(" [IMPORTANT]");
    }
    if let Some(tag) = task.work_state.tag_label() {
        out.push_str(&format!(" [{tag}]"));
    }
    if task.in_my_day {
        out.push_str(" [MY_DAY]");
    }
    if !task.due_date.trim().is_empty() {
        out.push_str(&format!(" (due: {})", task.due_date));
    }
    if !task.reminder_at.trim().is_empty() {
        out.push_str(&format!(" (remind: {})", task.reminder_at));
    }
    if task.recurrence != RecurrenceRule::None {
        if task.recurrence == RecurrenceRule::Weekly && !task.recurrence_weekdays.is_empty() {
            let days: Vec<String> = task
                .recurrence_weekdays
                .iter()
                .map(|d| d.to_string())
                .collect();
            out.push_str(&format!(
                " (repeat: {}x{} days={})",
                task.recurrence.as_str(),
                task.recurrence_interval.max(1),
                days.join(",")
            ));
        } else if task.recurrence_interval > 1 {
            out.push_str(&format!(
                " (repeat: {}x{})",
                task.recurrence.as_str(),
                task.recurrence_interval
            ));
        } else {
            out.push_str(&format!(" (repeat: {})", task.recurrence.as_str()));
        }
    }
    if !task.assignee.trim().is_empty() {
        out.push_str(&format!(" (assignee: {})", task.assignee));
    }
    for tag in &task.tags {
        if !title_single.contains(&format!("#{tag}")) {
            out.push_str(&format!(" #{tag}"));
        }
    }
    out.push('\n');
    for step in &task.steps {
        let sc = if step.completed { "x" } else { " " };
        out.push_str(&format!("  - [{}] {}\n", sc, step.title));
    }
    for att in &task.attachments {
        if !att.path.trim().is_empty() {
            out.push_str(&format!("  - [FILE] {} ({})\n", att.name, att.path));
        } else {
            out.push_str(&format!("  - [FILE] {}\n", att.name));
        }
    }
    if !task.note.trim().is_empty() {
        for line in task.note.lines() {
            out.push_str(&format!("  > {}\n", line));
        }
    }
    for entry in &task.ledger {
        let resolved_tag = if entry.resolved { " [RESOLVED]" } else { "" };
        let step_tag = if entry.step_title_snapshot.trim().is_empty() {
            String::new()
        } else {
            format!(" [step: {}]", entry.step_title_snapshot)
        };
        let actor_tag = if entry.actor.trim().is_empty() {
            "unknown"
        } else {
            entry.actor.as_str()
        };
        out.push_str(&format!(
            "  - [{}]{}{} {}: {}\n",
            entry.kind.as_str().to_ascii_uppercase(),
            resolved_tag,
            step_tag,
            actor_tag,
            entry.summary
        ));
    }
}
