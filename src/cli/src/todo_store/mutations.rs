// ─────────────────────────────────────────────────────────────────────────────
// todo_store/mutations.rs — 分组、清单、任务、备注与子步骤的事务性写操作
// ─────────────────────────────────────────────────────────────────────────────

use super::datetime::{
    extract_hashtags, format_appended_note, local_now, normalize_line_breaks, normalize_tag_token,
    now_unix_ms, now_utc_rfc3339, parse_due_expr, parse_reminder_expr, shift_reminder_for_next_due,
    LocalDateTime, SimpleDate,
};
use super::types::{
    next_unique_id, AddTaskRequest, DoneTaskResult, LedgerKind, LedgerReportRequest,
    LedgerReportResult, NoteMutation, RecurrenceRule, ReopenTaskResult, StepStatus,
    TaskLedgerEntry, TodoAttachment, TodoList, TodoListGroup, TodoSortBy, TodoStep,
    TodoStoreError, TodoTask, UpdateTaskPatch, WalRecord, WorkState, LIST_TASKS,
};
use super::wal::CliTodoStore;
use crate::constants::TODO_VALID_LIST_COLORS;

impl CliTodoStore {
    pub fn create_group(&mut self, name: &str) -> Result<TodoListGroup, TodoStoreError> {
        let clean = name.trim();
        if clean.is_empty() {
            return Err(TodoStoreError::InvalidInput(
                "group name cannot be empty".into(),
            ));
        }
        self.with_write_tx(|this| {
            let group = TodoListGroup {
                id: next_unique_id("grp"),
                name: clean.to_string(),
                position: now_utc_rfc3339(),
                collapsed: false,
                created_at: now_unix_ms(),
            };
            let rec = WalRecord::UpsertGroup {
                group: group.clone(),
            };
            Self::apply_record_in_mem(&mut this.db, rec.clone());
            Ok((group, vec![rec]))
        })
    }

    pub fn rename_group(
        &mut self,
        group_ref: &str,
        new_name: &str,
    ) -> Result<TodoListGroup, TodoStoreError> {
        let clean = new_name.trim();
        if clean.is_empty() {
            return Err(TodoStoreError::InvalidInput(
                "new group name cannot be empty".into(),
            ));
        }
        self.with_write_tx(|this| {
            let gid = this.resolve_group(group_ref)?.id.clone();
            let idx = this
                .db
                .groups
                .iter()
                .position(|g| g.id == gid)
                .ok_or_else(|| {
                    TodoStoreError::NotFound(format!("group not found: '{}'", group_ref))
                })?;
            this.db.groups[idx].name = clean.to_string();
            let cloned = this.db.groups[idx].clone();
            Ok((
                cloned.clone(),
                vec![WalRecord::UpsertGroup { group: cloned }],
            ))
        })
    }

    pub fn delete_group(&mut self, group_ref: &str) -> Result<(TodoListGroup, usize), TodoStoreError> {
        self.with_write_tx(|this| {
            let target = this.resolve_group(group_ref)?.clone();
            let ungrouped_lists = this
                .db
                .lists
                .iter()
                .filter(|l| l.group_id == target.id)
                .count();
            let rec = WalRecord::DeleteGroup {
                group_id: target.id.clone(),
            };
            Self::apply_record_in_mem(&mut this.db, rec.clone());
            Ok(((target, ungrouped_lists), vec![rec]))
        })
    }

    pub fn create_list(
        &mut self,
        name: &str,
        group_ref: Option<&str>,
        color: Option<&str>,
        icon: Option<&str>,
    ) -> Result<TodoList, TodoStoreError> {
        let clean_name = name.trim();
        if clean_name.is_empty() {
            return Err(TodoStoreError::InvalidInput("list name cannot be empty".into()));
        }
        let resolved_color = match color.map(str::trim).filter(|s| !s.is_empty()) {
            None => "blue".to_string(),
            Some(c) => {
                let lc = c.to_ascii_lowercase();
                if TODO_VALID_LIST_COLORS.contains(&lc.as_str()) {
                    lc
                } else {
                    return Err(TodoStoreError::InvalidInput(format!(
                        "invalid list color '{}' (expected one of: {})",
                        c,
                        TODO_VALID_LIST_COLORS.join(", ")
                    )));
                }
            }
        };
        let resolved_icon = icon
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("list")
            .to_string();

        self.with_write_tx(|this| {
            let group_id = match group_ref.map(str::trim).filter(|s| !s.is_empty()) {
                None => String::new(),
                Some(g) => this.resolve_group(g)?.id.clone(),
            };
            let list = TodoList {
                id: next_unique_id("list"),
                name: clean_name.to_string(),
                color: resolved_color,
                icon: resolved_icon,
                created_at: now_unix_ms(),
                position: now_utc_rfc3339(),
                theme_id: String::new(),
                sort_by: TodoSortBy::Default,
                sort_asc: false,
                group_id,
            };
            let rec = WalRecord::UpsertList { list: list.clone() };
            Self::apply_record_in_mem(&mut this.db, rec.clone());
            Ok((list, vec![rec]))
        })
    }

    pub fn rename_list(
        &mut self,
        list_ref: &str,
        new_name: &str,
    ) -> Result<TodoList, TodoStoreError> {
        let clean = new_name.trim();
        if clean.is_empty() {
            return Err(TodoStoreError::InvalidInput(
                "new list name cannot be empty".into(),
            ));
        }
        self.with_write_tx(|this| {
            let lid = this.resolve_custom_list(list_ref)?.id.clone();
            let idx = this
                .db
                .lists
                .iter()
                .position(|l| l.id == lid)
                .ok_or_else(|| {
                    TodoStoreError::NotFound(format!("list not found: '{}'", list_ref))
                })?;
            this.db.lists[idx].name = clean.to_string();
            let cloned = this.db.lists[idx].clone();
            Ok((
                cloned.clone(),
                vec![WalRecord::UpsertList { list: cloned }],
            ))
        })
    }

    pub fn move_list_to_group(
        &mut self,
        list_ref: &str,
        group_ref: Option<&str>,
    ) -> Result<TodoList, TodoStoreError> {
        self.with_write_tx(|this| {
            let lid = this.resolve_custom_list(list_ref)?.id.clone();
            let target_group_id = match group_ref.map(str::trim).filter(|s| !s.is_empty()) {
                None => String::new(),
                Some(g) => this.resolve_group(g)?.id.clone(),
            };
            let idx = this
                .db
                .lists
                .iter()
                .position(|l| l.id == lid)
                .ok_or_else(|| {
                    TodoStoreError::NotFound(format!("list not found: '{}'", list_ref))
                })?;
            let mut records = Vec::new();
            if this.db.lists[idx].group_id != target_group_id {
                this.db.lists[idx].group_id = target_group_id;
                records.push(WalRecord::UpsertList {
                    list: this.db.lists[idx].clone(),
                });
            }
            Ok((this.db.lists[idx].clone(), records))
        })
    }

    pub fn delete_list(
        &mut self,
        list_ref: &str,
        delete_tasks: bool,
    ) -> Result<(TodoList, usize), TodoStoreError> {
        self.with_write_tx(|this| {
            let target = this.resolve_custom_list(list_ref)?.clone();
            let affected_tasks = this
                .db
                .tasks
                .iter()
                .filter(|t| t.list_id == target.id)
                .count();
            let rec = WalRecord::DeleteListWithTasks {
                list_id: target.id.clone(),
                delete_tasks,
            };
            Self::apply_record_in_mem(&mut this.db, rec.clone());
            Ok(((target, affected_tasks), vec![rec]))
        })
    }

    pub fn add_task(&mut self, req: AddTaskRequest) -> Result<TodoTask, TodoStoreError> {
        let norm_title = normalize_line_breaks(&req.title);
        let clean_title = norm_title.trim();
        if clean_title.is_empty() {
            return Err(TodoStoreError::InvalidInput(
                "task title cannot be empty".into(),
            ));
        }
        let now_dt = local_now();
        let today_date = now_dt.date();
        let today_str = today_date.format_ymd();

        let due_date = match req.due_expr.as_deref() {
            Some(expr) => parse_due_expr(expr, today_date)?,
            None => String::new(),
        };
        let reminder_at = match req.remind_expr.as_deref() {
            Some(expr) => parse_reminder_expr(expr)?,
            None => String::new(),
        };
        let norm_note = req
            .note
            .as_deref()
            .map(normalize_line_breaks)
            .unwrap_or_default();

        // 解析重复规则、间隔与每周星期几
        let recurrence = match (req.recurrence, req.recurrence_weekdays.is_empty()) {
            (Some(r), _) => r,
            (None, false) => RecurrenceRule::Weekly,
            (None, true) => RecurrenceRule::None,
        };
        let recurrence_interval = if recurrence == RecurrenceRule::None {
            1
        } else {
            let n = req.recurrence_interval.unwrap_or(1);
            if !(1..=99).contains(&n) {
                return Err(TodoStoreError::InvalidInput(format!(
                    "invalid --repeat-interval '{}' (expected 1..99)",
                    n
                )));
            }
            n
        };
        let recurrence_weekdays = if recurrence == RecurrenceRule::Weekly {
            let mut clean: Vec<u8> = req
                .recurrence_weekdays
                .iter()
                .copied()
                .filter(|&d| (1..=7).contains(&d))
                .collect();
            clean.sort_unstable();
            clean.dedup();
            clean
        } else {
            Vec::new()
        };

        // 解析外部路径引用附件（去重且绝不复制原文件）
        let mut attachments: Vec<TodoAttachment> = Vec::new();
        for p in &req.attach_paths {
            let att = TodoAttachment::from_local_path_ref(p)?;
            let key = att.dedup_key();
            if !attachments.iter().any(|cur| cur.dedup_key() == key) {
                attachments.push(att);
            }
        }

        // 标签：自动从标题提取 #tag 并合并显式 extra_tags
        let mut tags = extract_hashtags(clean_title);
        for raw_tag in &req.extra_tags {
            let clean_tag = normalize_tag_token(raw_tag)?;
            if !tags.iter().any(|t| t.eq_ignore_ascii_case(&clean_tag)) {
                tags.push(clean_tag);
            }
        }

        self.with_write_tx(|this| {
            let mut in_my_day = req.my_day;
            let mut important = req.important;
            let mut resolved_due = due_date;

            let list_id = match req.list.as_deref().map(str::trim).filter(|s| !s.is_empty()) {
                None => LIST_TASKS.to_string(),
                Some(raw) => match raw.to_ascii_lowercase().as_str() {
                    "tasks" | "inbox" => LIST_TASKS.to_string(),
                    "my_day" | "myday" => {
                        in_my_day = true;
                        LIST_TASKS.to_string()
                    }
                    "important" => {
                        important = true;
                        LIST_TASKS.to_string()
                    }
                    "planned" => {
                        if resolved_due.is_empty() {
                            resolved_due = today_str.clone();
                        }
                        LIST_TASKS.to_string()
                    }
                    _ => this.resolve_custom_list(raw)?.id.clone(),
                },
            };

            let now = now_unix_ms();
            let steps: Vec<TodoStep> = req
                .steps
                .iter()
                .map(|s| normalize_line_breaks(s))
                .map(|s| s.trim().to_string())
                .filter(|s| !s.is_empty())
                .map(|title| TodoStep {
                    id: next_unique_id("step"),
                    title,
                    completed: false,
                    status: StepStatus::Todo,
                    status_summary: String::new(),
                    updated_at: now,
                })
                .collect();

            let task = TodoTask {
                id: next_unique_id("task"),
                list_id,
                title: clean_title.to_string(),
                note: norm_note,
                completed: false,
                important,
                in_my_day,
                my_day_date: if in_my_day { today_str } else { String::new() },
                due_date: resolved_due,
                reminder_at,
                reminder_dismissed_at: String::new(),
                recurrence,
                recurrence_interval,
                recurrence_weekdays,
                assignee: req
                    .assignee
                    .as_deref()
                    .map(str::trim)
                    .unwrap_or("")
                    .to_string(),
                steps,
                tags,
                attached_path: String::new(),
                source_app: "tools3000-cli".to_string(),
                created_at: now,
                updated_at: now,
                completed_at: None,
                position: now_utc_rfc3339(),
                attachments,
                work_state: WorkState::Todo,
                ledger: Vec::new(),
                last_report_summary: String::new(),
                last_report_actor: String::new(),
                last_report_at: 0,
            };
            let rec = WalRecord::UpsertTask {
                task: Box::new(task.clone()),
            };
            Self::apply_record_in_mem(&mut this.db, rec.clone());
            Ok((task, vec![rec]))
        })
    }

    /// 幂等标记已完成：已完成任务再次调用仍保持已完成且不重复生成周期任务；
    /// 首次完成带重复周期的任务时，严格按 TodoStore 规则自动生成下一期任务。
    pub fn mark_done(
        &mut self,
        id_ref: &str,
        note_mutation: Option<NoteMutation>,
        agent: Option<&str>,
    ) -> Result<DoneTaskResult, TodoStoreError> {
        self.mark_done_at(id_ref, note_mutation, agent, local_now())
    }

    pub fn mark_done_at(
        &mut self,
        id_ref: &str,
        note_mutation: Option<NoteMutation>,
        agent: Option<&str>,
        now_dt: LocalDateTime,
    ) -> Result<DoneTaskResult, TodoStoreError> {
        let timestamp_hm = now_dt.format_hm();
        let today = now_dt.date();
        self.with_write_tx(|this| {
            let resolved_id = this.resolve_task_id(id_ref)?;
            let idx = this
                .db
                .tasks
                .iter()
                .position(|t| t.id == resolved_id)
                .ok_or_else(|| TodoStoreError::NotFound(format!("task not found: '{}'", id_ref)))?;

            let now = now_unix_ms();
            let already_completed = this.db.tasks[idx].completed;
            let mut mutated = false;

            if !already_completed {
                this.db.tasks[idx].completed = true;
                this.db.tasks[idx].completed_at = Some(now);
                this.db.tasks[idx].recompute_rollup();
                mutated = true;
            }

            if let Some(note_op) = note_mutation {
                let next_note = match note_op {
                    NoteMutation::Set(raw) => normalize_line_breaks(&raw),
                    NoteMutation::Append(raw) => {
                        format_appended_note(&this.db.tasks[idx].note, &raw, &timestamp_hm, agent)
                    }
                };
                if next_note != this.db.tasks[idx].note {
                    this.db.tasks[idx].note = next_note;
                    mutated = true;
                }
            }

            let mut records = Vec::new();
            if mutated {
                this.db.tasks[idx].updated_at = now;
                records.push(WalRecord::UpsertTask {
                    task: Box::new(this.db.tasks[idx].clone()),
                });
            }
            let updated = this.db.tasks[idx].clone();

            let mut next_task_opt = None;
            if !already_completed && updated.recurrence != RecurrenceRule::None {
                let base = SimpleDate::parse_ymd(&updated.due_date).unwrap_or(today);
                if let Some(next_due) = updated.recurrence.next_due_date_with_options(
                    base,
                    updated.recurrence_interval,
                    &updated.recurrence_weekdays,
                ) {
                    let mut next_task = updated.clone();
                    next_task.id = next_unique_id("task");
                    next_task.completed = false;
                    next_task.completed_at = None;
                    next_task.created_at = now;
                    next_task.updated_at = now;
                    next_task.position = now_utc_rfc3339();
                    next_task.due_date = next_due.format_ymd();
                    next_task.in_my_day = false;
                    next_task.my_day_date.clear();
                    next_task.reminder_dismissed_at.clear();
                    if !updated.reminder_at.trim().is_empty() {
                        next_task.reminder_at =
                            shift_reminder_for_next_due(&updated.reminder_at, next_due);
                    }
                    for step in &mut next_task.steps {
                        step.completed = false;
                        step.status = StepStatus::Todo;
                        step.status_summary.clear();
                        step.updated_at = now;
                    }
                    next_task.work_state = WorkState::Todo;
                    next_task.ledger.clear();
                    next_task.last_report_summary.clear();
                    next_task.last_report_actor.clear();
                    next_task.last_report_at = 0;
                    let next_rec = WalRecord::UpsertTask {
                        task: Box::new(next_task.clone()),
                    };
                    Self::apply_record_in_mem(&mut this.db, next_rec.clone());
                    records.push(next_rec);
                    next_task_opt = Some(next_task);
                }
            }

            Ok((
                DoneTaskResult {
                    task: updated,
                    already_completed,
                    next_task: next_task_opt,
                },
                records,
            ))
        })
    }

    pub fn reopen_task(
        &mut self,
        id_ref: &str,
        append_note: Option<&str>,
        agent: Option<&str>,
    ) -> Result<ReopenTaskResult, TodoStoreError> {
        self.reopen_task_at(id_ref, append_note, agent, local_now())
    }

    pub fn reopen_task_at(
        &mut self,
        id_ref: &str,
        append_note: Option<&str>,
        agent: Option<&str>,
        now_dt: LocalDateTime,
    ) -> Result<ReopenTaskResult, TodoStoreError> {
        let timestamp_hm = now_dt.format_hm();
        self.with_write_tx(|this| {
            let resolved_id = this.resolve_task_id(id_ref)?;
            let idx = this
                .db
                .tasks
                .iter()
                .position(|t| t.id == resolved_id)
                .ok_or_else(|| TodoStoreError::NotFound(format!("task not found: '{}'", id_ref)))?;

            let already_open = !this.db.tasks[idx].completed;
            let mut mutated = false;
            if !already_open {
                this.db.tasks[idx].completed = false;
                this.db.tasks[idx].completed_at = None;
                this.db.tasks[idx].recompute_rollup();
                mutated = true;
            }
            if let Some(text) = append_note {
                let next_note =
                    format_appended_note(&this.db.tasks[idx].note, text, &timestamp_hm, agent);
                if next_note != this.db.tasks[idx].note {
                    this.db.tasks[idx].note = next_note;
                    mutated = true;
                }
            }

            let mut records = Vec::new();
            if mutated {
                this.db.tasks[idx].updated_at = now_unix_ms();
                records.push(WalRecord::UpsertTask {
                    task: Box::new(this.db.tasks[idx].clone()),
                });
            }
            Ok((
                ReopenTaskResult {
                    task: this.db.tasks[idx].clone(),
                    already_open,
                },
                records,
            ))
        })
    }

    pub fn mutate_note(
        &mut self,
        id_ref: &str,
        mutation: NoteMutation,
        agent: Option<&str>,
    ) -> Result<TodoTask, TodoStoreError> {
        self.mutate_note_at(id_ref, mutation, agent, local_now())
    }

    pub fn mutate_note_at(
        &mut self,
        id_ref: &str,
        mutation: NoteMutation,
        agent: Option<&str>,
        now_dt: LocalDateTime,
    ) -> Result<TodoTask, TodoStoreError> {
        let timestamp_hm = now_dt.format_hm();
        self.with_write_tx(|this| {
            let resolved_id = this.resolve_task_id(id_ref)?;
            let idx = this
                .db
                .tasks
                .iter()
                .position(|t| t.id == resolved_id)
                .ok_or_else(|| TodoStoreError::NotFound(format!("task not found: '{}'", id_ref)))?;

            let next_note = match mutation {
                NoteMutation::Set(raw) => normalize_line_breaks(&raw),
                NoteMutation::Append(raw) => {
                    format_appended_note(&this.db.tasks[idx].note, &raw, &timestamp_hm, agent)
                }
            };
            let mut records = Vec::new();
            if next_note != this.db.tasks[idx].note {
                this.db.tasks[idx].note = next_note;
                this.db.tasks[idx].updated_at = now_unix_ms();
                records.push(WalRecord::UpsertTask {
                    task: Box::new(this.db.tasks[idx].clone()),
                });
            }
            Ok((this.db.tasks[idx].clone(), records))
        })
    }

    pub fn update_task(
        &mut self,
        id_ref: &str,
        patch: UpdateTaskPatch,
    ) -> Result<TodoTask, TodoStoreError> {
        if patch.is_empty() {
            return Err(TodoStoreError::InvalidInput(
                "update requires at least one field option (--title, --due, --remind, --important, --my-day, --list, --assignee, --repeat, --repeat-interval, --repeat-days, --attach, --tag-add, --tag-rm)".into(),
            ));
        }
        let today = local_now().date();
        let today_str = today.format_ymd();

        let parsed_due = match &patch.due {
            Some(Some(expr)) => Some(Some(parse_due_expr(expr, today)?)),
            Some(None) => Some(None),
            None => None,
        };
        let parsed_remind = match &patch.remind {
            Some(Some(expr)) => Some(Some(parse_reminder_expr(expr)?)),
            Some(None) => Some(None),
            None => None,
        };
        if let Some(n) = patch.recurrence_interval
            && !(1..=99).contains(&n)
        {
            return Err(TodoStoreError::InvalidInput(format!(
                "invalid --repeat-interval '{}' (expected 1..99)",
                n
            )));
        }
        let new_attachments: Vec<TodoAttachment> = patch
            .attach_paths
            .iter()
            .map(|p| TodoAttachment::from_local_path_ref(p))
            .collect::<Result<Vec<_>, _>>()?;
        let normalized_tags_add: Vec<String> = patch
            .tags_add
            .iter()
            .map(|t| normalize_tag_token(t))
            .collect::<Result<Vec<_>, _>>()?;
        let normalized_tags_rm: Vec<String> = patch
            .tags_rm
            .iter()
            .map(|t| normalize_tag_token(t))
            .collect::<Result<Vec<_>, _>>()?;

        self.with_write_tx(|this| {
            let resolved_id = this.resolve_task_id(id_ref)?;
            let resolved_list_id = match patch.list.as_deref() {
                None => None,
                Some(raw) => {
                    let trimmed = raw.trim();
                    if trimmed.eq_ignore_ascii_case("tasks")
                        || trimmed.eq_ignore_ascii_case("inbox")
                    {
                        Some(LIST_TASKS.to_string())
                    } else {
                        Some(this.resolve_custom_list(trimmed)?.id.clone())
                    }
                }
            };

            let idx = this
                .db
                .tasks
                .iter()
                .position(|t| t.id == resolved_id)
                .ok_or_else(|| TodoStoreError::NotFound(format!("task not found: '{}'", id_ref)))?;

            let task = &mut this.db.tasks[idx];
            if let Some(ref raw_title) = patch.title {
                let norm = normalize_line_breaks(raw_title);
                let trimmed = norm.trim();
                if trimmed.is_empty() {
                    return Err(TodoStoreError::InvalidInput(
                        "task title cannot be empty".into(),
                    ));
                }
                task.title = trimmed.to_string();
                let extracted = extract_hashtags(trimmed);
                // 若未显式增删标签，同步标题中 #标签；若已有手动标签也保留非重复项或与标题一致
                if normalized_tags_add.is_empty() && normalized_tags_rm.is_empty() {
                    task.tags = extracted;
                } else {
                    for tg in extracted {
                        if !task.tags.iter().any(|x| x.eq_ignore_ascii_case(&tg)) {
                            task.tags.push(tg);
                        }
                    }
                }
            }
            for tg in &normalized_tags_add {
                if !task.tags.iter().any(|x| x.eq_ignore_ascii_case(tg)) {
                    task.tags.push(tg.clone());
                }
            }
            if !normalized_tags_rm.is_empty() {
                task.tags
                    .retain(|x| !normalized_tags_rm.iter().any(|rm| x.eq_ignore_ascii_case(rm)));
            }
            if let Some(due_opt) = parsed_due {
                task.due_date = due_opt.unwrap_or_default();
            }
            if let Some(rem_opt) = parsed_remind {
                let next_rem = rem_opt.unwrap_or_default();
                if task.reminder_at != next_rem {
                    task.reminder_at = next_rem;
                    task.reminder_dismissed_at.clear();
                }
            }
            if let Some(imp) = patch.important {
                task.important = imp;
            }
            if let Some(md) = patch.my_day {
                task.in_my_day = md;
                task.my_day_date = if md { today_str } else { String::new() };
            }
            if let Some(lid) = resolved_list_id {
                task.list_id = lid;
            }
            if let Some(assignee_opt) = patch.assignee {
                task.assignee = assignee_opt
                    .map(|s| s.trim().to_string())
                    .unwrap_or_default();
            }
            if let Some(rule) = patch.recurrence {
                task.recurrence = rule;
                if rule == RecurrenceRule::None {
                    task.recurrence_interval = 1;
                    task.recurrence_weekdays.clear();
                } else if rule != RecurrenceRule::Weekly {
                    task.recurrence_weekdays.clear();
                }
            }
            if let Some(interval) = patch.recurrence_interval
                && task.recurrence != RecurrenceRule::None
            {
                task.recurrence_interval = interval;
            }
            if let Some(ref days) = patch.recurrence_weekdays {
                if task.recurrence == RecurrenceRule::None && patch.recurrence.is_none() {
                    task.recurrence = RecurrenceRule::Weekly;
                }
                if task.recurrence == RecurrenceRule::Weekly {
                    let mut clean: Vec<u8> = days
                        .iter()
                        .copied()
                        .filter(|&d| (1..=7).contains(&d))
                        .collect();
                    clean.sort_unstable();
                    clean.dedup();
                    task.recurrence_weekdays = clean;
                }
            }
            for att in new_attachments {
                let key = att.dedup_key();
                if !task.attachments.iter().any(|cur| cur.dedup_key() == key) {
                    task.attachments.push(att);
                }
            }

            task.updated_at = now_unix_ms();
            let cloned = task.clone();
            Ok((
                cloned.clone(),
                vec![WalRecord::UpsertTask {
                    task: Box::new(cloned),
                }],
            ))
        })
    }

    pub fn add_step(
        &mut self,
        task_ref: &str,
        step_title: &str,
    ) -> Result<(TodoTask, TodoStep), TodoStoreError> {
        let norm = normalize_line_breaks(step_title);
        let clean = norm.trim();
        if clean.is_empty() {
            return Err(TodoStoreError::InvalidInput(
                "step title cannot be empty".into(),
            ));
        }
        self.with_write_tx(|this| {
            let resolved_id = this.resolve_task_id(task_ref)?;
            let idx = this
                .db
                .tasks
                .iter()
                .position(|t| t.id == resolved_id)
                .ok_or_else(|| {
                    TodoStoreError::NotFound(format!("task not found: '{}'", task_ref))
                })?;
            let now = now_unix_ms();
            let step = TodoStep {
                id: next_unique_id("step"),
                title: clean.to_string(),
                completed: false,
                status: StepStatus::Todo,
                status_summary: String::new(),
                updated_at: now,
            };
            this.db.tasks[idx].steps.push(step.clone());
            this.db.tasks[idx].recompute_rollup();
            this.db.tasks[idx].updated_at = now;
            let cloned = this.db.tasks[idx].clone();
            Ok((
                (cloned.clone(), step),
                vec![WalRecord::UpsertTask {
                    task: Box::new(cloned),
                }],
            ))
        })
    }

    fn resolve_step_index(task: &TodoTask, step_ref: &str) -> Result<usize, TodoStoreError> {
        let q = step_ref.trim();
        if q.is_empty() {
            return Err(TodoStoreError::InvalidInput(
                "step id or 1-based index cannot be empty".into(),
            ));
        }
        // 1. 若输入为正整数，优先按 1-based 序号定位
        if let Ok(one_based) = q.parse::<usize>() {
            if one_based >= 1 && one_based <= task.steps.len() {
                return Ok(one_based - 1);
            }
            if !task.steps.iter().any(|s| s.id == q) {
                return Err(TodoStoreError::NotFound(format!(
                    "step index {} out of range (task '{}' has {} steps)",
                    one_based,
                    task.id,
                    task.steps.len()
                )));
            }
        }
        // 2. 精确 ID 匹配
        if let Some(pos) = task.steps.iter().position(|s| s.id == q) {
            return Ok(pos);
        }
        let lower = q.to_ascii_lowercase();
        if let Some(pos) = task
            .steps
            .iter()
            .position(|s| s.id.eq_ignore_ascii_case(&lower))
        {
            return Ok(pos);
        }
        // 3. ID 短前缀匹配
        let matches: Vec<(usize, String, String)> = task
            .steps
            .iter()
            .enumerate()
            .filter(|(_, s)| s.id.to_ascii_lowercase().starts_with(&lower))
            .map(|(idx, s)| (idx, s.id.clone(), format!("#{} {}", idx + 1, s.title)))
            .collect();
        match matches.len() {
            0 => Err(TodoStoreError::NotFound(format!(
                "step not found: '{}' in task '{}'",
                q, task.id
            ))),
            1 => Ok(matches[0].0),
            _ => Err(TodoStoreError::Ambiguous {
                kind: "step id",
                input: q.to_string(),
                candidates: matches.into_iter().map(|(_, id, lbl)| (id, lbl)).collect(),
            }),
        }
    }

    pub fn set_step_completed(
        &mut self,
        task_ref: &str,
        step_ref: &str,
        completed: bool,
    ) -> Result<(TodoTask, TodoStep, bool), TodoStoreError> {
        self.with_write_tx(|this| {
            let resolved_id = this.resolve_task_id(task_ref)?;
            let idx = this
                .db
                .tasks
                .iter()
                .position(|t| t.id == resolved_id)
                .ok_or_else(|| {
                    TodoStoreError::NotFound(format!("task not found: '{}'", task_ref))
                })?;
            let sidx = Self::resolve_step_index(&this.db.tasks[idx], step_ref)?;
            let already = this.db.tasks[idx].steps[sidx].completed == completed;
            let mut records = Vec::new();
            if !already {
                let now = now_unix_ms();
                this.db.tasks[idx].steps[sidx].completed = completed;
                this.db.tasks[idx].steps[sidx].status = if completed {
                    StepStatus::Done
                } else {
                    StepStatus::Todo
                };
                this.db.tasks[idx].steps[sidx].updated_at = now;
                this.db.tasks[idx].recompute_rollup();
                this.db.tasks[idx].updated_at = now;
                records.push(WalRecord::UpsertTask {
                    task: Box::new(this.db.tasks[idx].clone()),
                });
            }
            let step = this.db.tasks[idx].steps[sidx].clone();
            let task = this.db.tasks[idx].clone();
            Ok(((task, step, already), records))
        })
    }

    pub fn rename_step(
        &mut self,
        task_ref: &str,
        step_ref: &str,
        new_title: &str,
    ) -> Result<(TodoTask, TodoStep), TodoStoreError> {
        let norm = normalize_line_breaks(new_title);
        let clean = norm.trim();
        if clean.is_empty() {
            return Err(TodoStoreError::InvalidInput(
                "new step title cannot be empty".into(),
            ));
        }
        self.with_write_tx(|this| {
            let resolved_id = this.resolve_task_id(task_ref)?;
            let idx = this
                .db
                .tasks
                .iter()
                .position(|t| t.id == resolved_id)
                .ok_or_else(|| {
                    TodoStoreError::NotFound(format!("task not found: '{}'", task_ref))
                })?;
            let sidx = Self::resolve_step_index(&this.db.tasks[idx], step_ref)?;
            this.db.tasks[idx].steps[sidx].title = clean.to_string();
            this.db.tasks[idx].updated_at = now_unix_ms();
            let step = this.db.tasks[idx].steps[sidx].clone();
            let task = this.db.tasks[idx].clone();
            Ok((
                (task.clone(), step),
                vec![WalRecord::UpsertTask {
                    task: Box::new(task),
                }],
            ))
        })
    }

    pub fn remove_step(
        &mut self,
        task_ref: &str,
        step_ref: &str,
    ) -> Result<(TodoTask, TodoStep), TodoStoreError> {
        self.with_write_tx(|this| {
            let resolved_id = this.resolve_task_id(task_ref)?;
            let idx = this
                .db
                .tasks
                .iter()
                .position(|t| t.id == resolved_id)
                .ok_or_else(|| {
                    TodoStoreError::NotFound(format!("task not found: '{}'", task_ref))
                })?;
            let sidx = Self::resolve_step_index(&this.db.tasks[idx], step_ref)?;
            let removed = this.db.tasks[idx].steps.remove(sidx);
            this.db.tasks[idx].recompute_rollup();
            this.db.tasks[idx].updated_at = now_unix_ms();
            let task = this.db.tasks[idx].clone();
            Ok((
                (task.clone(), removed),
                vec![WalRecord::UpsertTask {
                    task: Box::new(task),
                }],
            ))
        })
    }

    fn resolve_ledger_entry_index(
        task: &TodoTask,
        entry_ref: &str,
    ) -> Result<usize, TodoStoreError> {
        let q = entry_ref.trim();
        if q.is_empty() {
            return Err(TodoStoreError::InvalidInput(
                "ledger entry id cannot be empty".into(),
            ));
        }
        if let Some(pos) = task.ledger.iter().position(|e| e.id == q) {
            return Ok(pos);
        }
        let lower = q.to_ascii_lowercase();
        if let Some(pos) = task
            .ledger
            .iter()
            .position(|e| e.id.eq_ignore_ascii_case(&lower))
        {
            return Ok(pos);
        }
        let matches: Vec<(usize, String, String)> = task
            .ledger
            .iter()
            .enumerate()
            .filter(|(_, e)| e.id.to_ascii_lowercase().starts_with(&lower))
            .map(|(i, e)| (i, e.id.clone(), e.summary.clone()))
            .collect();
        match matches.len() {
            0 => Err(TodoStoreError::NotFound(format!(
                "ledger entry not found: '{}' in task '{}'",
                q, task.id
            ))),
            1 => Ok(matches[0].0),
            _ => Err(TodoStoreError::Ambiguous {
                kind: "ledger entry id",
                input: q.to_string(),
                candidates: matches.into_iter().map(|(_, id, s)| (id, s)).collect(),
            }),
        }
    }

    /// 记录任务或指定子步骤的来龙去脉/异常/待定/拍板/验收汇报，并自动向上 Roll-up
    pub fn report_task_ledger(
        &mut self,
        task_ref: &str,
        req: LedgerReportRequest,
    ) -> Result<LedgerReportResult, TodoStoreError> {
        let norm_summary = normalize_line_breaks(&req.summary).trim().to_string();
        if norm_summary.is_empty() && req.resolve_entry_ref.is_none() {
            return Err(TodoStoreError::InvalidInput(
                "report requires --summary <text> (or --resolve <entry-id>)".into(),
            ));
        }
        let norm_detail = req
            .detail
            .as_deref()
            .map(|d| normalize_line_breaks(d).trim().to_string())
            .unwrap_or_default();
        let actor = req
            .actor
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or("cli-agent")
            .to_string();
        let mut artifacts: Vec<String> = Vec::new();
        for raw in &req.artifacts {
            let trimmed = raw.trim();
            if !trimmed.is_empty()
                && !artifacts
                    .iter()
                    .any(|existing| existing.eq_ignore_ascii_case(trimmed))
            {
                artifacts.push(trimmed.to_string());
            }
        }

        self.with_write_tx(|this| {
            let resolved_id = this.resolve_task_id(task_ref)?;
            let idx = this
                .db
                .tasks
                .iter()
                .position(|t| t.id == resolved_id)
                .ok_or_else(|| {
                    TodoStoreError::NotFound(format!("task not found: '{}'", task_ref))
                })?;

            let now = now_unix_ms();
            let mut resolved_entry_id: Option<String> = None;
            let mut inherited_step_id: Option<String> = None;
            if let Some(ref res_ref) = req.resolve_entry_ref {
                let eidx = Self::resolve_ledger_entry_index(&this.db.tasks[idx], res_ref)?;
                let target = &mut this.db.tasks[idx].ledger[eidx];
                target.resolved = true;
                target.resolved_at = Some(now);
                target.resolved_by = actor.clone();
                resolved_entry_id = Some(target.id.clone());
                inherited_step_id = target.step_id.clone();
            }

            let step_idx_opt = if let Some(ref sref) = req.step_ref {
                Some(Self::resolve_step_index(&this.db.tasks[idx], sref)?)
            } else if let Some(ref sid) = inherited_step_id {
                this.db.tasks[idx].steps.iter().position(|s| &s.id == sid)
            } else {
                None
            };

            let (step_id, step_title_snapshot) = if let Some(sidx) = step_idx_opt {
                let st = &mut this.db.tasks[idx].steps[sidx];
                st.updated_at = now;
                if req.mark_step_done {
                    st.completed = true;
                    st.status = StepStatus::Done;
                } else {
                    match req.kind {
                        LedgerKind::Error => {
                            st.completed = false;
                            st.status = StepStatus::Blocked;
                        }
                        LedgerKind::Pending => {
                            st.completed = false;
                            st.status = StepStatus::PendingDecision;
                        }
                        LedgerKind::Progress | LedgerKind::Decision | LedgerKind::Review => {
                            if !st.completed {
                                st.status = StepStatus::InProgress;
                            }
                        }
                        LedgerKind::Note => {}
                    }
                }
                (Some(st.id.clone()), st.title.clone())
            } else {
                (None, String::new())
            };

            let final_summary = if !norm_summary.is_empty() {
                norm_summary
            } else if let Some(ref rid) = resolved_entry_id {
                format!("Resolved entry {}", rid)
            } else {
                String::new()
            };

            let entry = TaskLedgerEntry {
                id: next_unique_id("led"),
                step_id,
                step_title_snapshot,
                kind: req.kind,
                actor,
                summary: final_summary,
                detail: norm_detail,
                artifacts,
                resolved: matches!(req.kind, LedgerKind::Decision | LedgerKind::Note),
                resolved_at: if matches!(req.kind, LedgerKind::Decision) {
                    Some(now)
                } else {
                    None
                },
                resolved_by: String::new(),
                created_at: now,
            };

            this.db.tasks[idx].ledger.push(entry.clone());
            this.db.tasks[idx].recompute_rollup();
            this.db.tasks[idx].updated_at = now;
            let task = this.db.tasks[idx].clone();
            Ok((
                LedgerReportResult {
                    task: task.clone(),
                    entry,
                    resolved_entry_id,
                },
                vec![WalRecord::UpsertTask {
                    task: Box::new(task),
                }],
            ))
        })
    }

    pub fn delete_task(&mut self, id_ref: &str) -> Result<TodoTask, TodoStoreError> {
        self.with_write_tx(|this| {
            let resolved_id = this.resolve_task_id(id_ref)?;
            let idx = this
                .db
                .tasks
                .iter()
                .position(|t| t.id == resolved_id)
                .ok_or_else(|| TodoStoreError::NotFound(format!("task not found: '{}'", id_ref)))?;
            let removed = this.db.tasks.remove(idx);
            Ok((
                removed,
                vec![WalRecord::DeleteTask {
                    task_id: resolved_id,
                }],
            ))
        })
    }
}
