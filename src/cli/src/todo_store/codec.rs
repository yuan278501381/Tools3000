// ─────────────────────────────────────────────────────────────────────────────
// todo_store/codec.rs — TodoDatabase / WalRecord JSON 编解码（与 todo_engine 字节级一致）
// ─────────────────────────────────────────────────────────────────────────────

use super::types::{
    KanbanStatus, KanbanStatusKind, LedgerKind, ListViewPref, RecurrenceRule, StepStatus,
    TaskLedgerEntry, TodoAttachment, TodoDatabase, TodoList, TodoListGroup, TodoSortBy, TodoStep,
    TodoTask, WalRecord, WorkState, LIST_TASKS,
};
use crate::constants::TODO_SCHEMA_VERSION;
use crate::json::JsonValue;
use std::collections::BTreeMap;
use std::path::Path;

// ─────────────────────────────────────────────────────────────────────────────
// JSON 编解码（严格与 serde_json 的 TodoDatabase / WalRecord 100% 字节级一致）
// ─────────────────────────────────────────────────────────────────────────────

fn json_str(v: &JsonValue, key: &str, default: &str) -> String {
    v.get(key)
        .and_then(|x| x.as_str())
        .map(|s| s.to_string())
        .unwrap_or_else(|| default.to_string())
}

fn json_bool(v: &JsonValue, key: &str, default: bool) -> bool {
    v.get(key).and_then(|x| x.as_bool()).unwrap_or(default)
}

fn json_i64(v: &JsonValue, key: &str, default: i64) -> i64 {
    v.get(key).and_then(|x| x.as_i64()).unwrap_or(default)
}

fn json_u64(v: &JsonValue, key: &str, default: u64) -> u64 {
    v.get(key).and_then(|x| x.as_u64()).unwrap_or(default)
}

fn json_u32(v: &JsonValue, key: &str, default: u32) -> u32 {
    v.get(key)
        .and_then(|x| x.as_u64())
        .and_then(|n| u32::try_from(n).ok())
        .unwrap_or(default)
}

impl KanbanStatus {
    pub fn from_json(v: &JsonValue) -> Option<Self> {
        let id = v.get("id")?.as_str()?.to_string();
        let name = v.get("name")?.as_str()?.to_string();
        Some(Self {
            id,
            name,
            color: json_str(v, "color", ""),
            kind: KanbanStatusKind::from_str_loose(&json_str(v, "kind", "todo")),
            collapsed: json_bool(v, "collapsed", false),
            created_at: json_i64(v, "created_at", 0),
        })
    }

    pub fn to_json(&self) -> JsonValue {
        let mut obj = JsonValue::object();
        obj.insert("id", JsonValue::String(self.id.clone()));
        obj.insert("name", JsonValue::String(self.name.clone()));
        obj.insert("color", JsonValue::String(self.color.clone()));
        obj.insert(
            "kind",
            JsonValue::String(self.kind.as_str().to_string()),
        );
        obj.insert("collapsed", JsonValue::Bool(self.collapsed));
        obj.insert("created_at", JsonValue::Int(self.created_at));
        obj
    }
}

impl ListViewPref {
    pub fn from_json(v: &JsonValue) -> Self {
        Self {
            theme_id: json_str(v, "theme_id", ""),
            sort_by: TodoSortBy::from_str_loose(&json_str(v, "sort_by", "default")),
            sort_asc: json_bool(v, "sort_asc", false),
            view_mode: json_str(v, "view_mode", ""),
        }
    }

    pub fn to_json(&self) -> JsonValue {
        let mut obj = JsonValue::object();
        obj.insert("theme_id", JsonValue::String(self.theme_id.clone()));
        obj.insert(
            "sort_by",
            JsonValue::String(self.sort_by.as_str().to_string()),
        );
        obj.insert("sort_asc", JsonValue::Bool(self.sort_asc));
        obj.insert("view_mode", JsonValue::String(self.view_mode.clone()));
        obj
    }
}

impl TaskLedgerEntry {
    pub fn from_json(v: &JsonValue) -> Option<Self> {
        let id = v.get("id")?.as_str()?.to_string();
        let step_id = v
            .get("step_id")
            .and_then(|x| x.as_str())
            .map(|s| s.to_string())
            .filter(|s| !s.is_empty());
        let artifacts = v
            .get("artifacts")
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        let resolved_at = v.get("resolved_at").and_then(|x| x.as_i64());
        Some(Self {
            id,
            step_id,
            step_title_snapshot: json_str(v, "step_title_snapshot", ""),
            kind: LedgerKind::from_str_loose(&json_str(v, "kind", "progress")),
            actor: json_str(v, "actor", ""),
            summary: json_str(v, "summary", ""),
            detail: json_str(v, "detail", ""),
            artifacts,
            resolved: json_bool(v, "resolved", false),
            resolved_at,
            resolved_by: json_str(v, "resolved_by", ""),
            created_at: json_i64(v, "created_at", 0),
        })
    }

    pub fn to_json(&self) -> JsonValue {
        let mut obj = JsonValue::object();
        obj.insert("id", JsonValue::String(self.id.clone()));
        obj.insert(
            "step_id",
            match &self.step_id {
                Some(s) => JsonValue::String(s.clone()),
                None => JsonValue::Null,
            },
        );
        obj.insert(
            "step_title_snapshot",
            JsonValue::String(self.step_title_snapshot.clone()),
        );
        obj.insert("kind", JsonValue::String(self.kind.as_str().to_string()));
        obj.insert("actor", JsonValue::String(self.actor.clone()));
        obj.insert("summary", JsonValue::String(self.summary.clone()));
        obj.insert("detail", JsonValue::String(self.detail.clone()));
        obj.insert(
            "artifacts",
            JsonValue::Array(
                self.artifacts
                    .iter()
                    .map(|a| JsonValue::String(a.clone()))
                    .collect(),
            ),
        );
        obj.insert("resolved", JsonValue::Bool(self.resolved));
        obj.insert(
            "resolved_at",
            match self.resolved_at {
                Some(ts) => JsonValue::Int(ts),
                None => JsonValue::Null,
            },
        );
        obj.insert("resolved_by", JsonValue::String(self.resolved_by.clone()));
        obj.insert("created_at", JsonValue::Int(self.created_at));
        obj
    }
}

impl TodoStep {
    pub fn from_json(v: &JsonValue) -> Option<Self> {
        let id = v.get("id")?.as_str()?.to_string();
        let title = v.get("title")?.as_str()?.to_string();
        let completed = json_bool(v, "completed", false);
        let status = match v.get("status").and_then(|x| x.as_str()) {
            Some(raw) => StepStatus::from_str_loose(raw),
            None => {
                if completed {
                    StepStatus::Done
                } else {
                    StepStatus::Todo
                }
            }
        };
        Some(Self {
            id,
            title,
            completed,
            status,
            status_summary: json_str(v, "status_summary", ""),
            updated_at: json_i64(v, "updated_at", 0),
        })
    }

    pub fn to_json(&self) -> JsonValue {
        let mut obj = JsonValue::object();
        obj.insert("id", JsonValue::String(self.id.clone()));
        obj.insert("title", JsonValue::String(self.title.clone()));
        obj.insert("completed", JsonValue::Bool(self.completed));
        obj.insert(
            "status",
            JsonValue::String(self.status.as_str().to_string()),
        );
        obj.insert(
            "status_summary",
            JsonValue::String(self.status_summary.clone()),
        );
        obj.insert("updated_at", JsonValue::Int(self.updated_at));
        obj
    }
}

impl TodoAttachment {
    pub fn from_json_seq(arr: &[JsonValue]) -> Vec<Self> {
        let mut out = Vec::new();
        for (idx, item) in arr.iter().enumerate() {
            let n = idx + 1;
            if let Some(s) = item.as_str() {
                if !s.trim().is_empty() {
                    out.push(Self::from_legacy_name(
                        format!("att_legacy_{n}"),
                        s.to_string(),
                    ));
                }
            } else if matches!(item, JsonValue::Object(_)) {
                let mut id = json_str(item, "id", "");
                let mut name = json_str(item, "name", "");
                let path = json_str(item, "path", "");
                if id.trim().is_empty() {
                    id = format!("att_{n}");
                }
                if name.trim().is_empty() && !path.trim().is_empty() {
                    name = Path::new(&path)
                        .file_name()
                        .map(|f| f.to_string_lossy().to_string())
                        .unwrap_or_else(|| path.clone());
                }
                if !name.trim().is_empty() {
                    out.push(Self {
                        id,
                        name,
                        path,
                        size_bytes: json_u64(item, "size_bytes", 0),
                        is_managed_copy: json_bool(item, "is_managed_copy", false),
                        added_at: json_i64(item, "added_at", 0),
                    });
                }
            }
        }
        out
    }

    pub fn to_json(&self) -> JsonValue {
        let mut obj = JsonValue::object();
        obj.insert("id", JsonValue::String(self.id.clone()));
        obj.insert("name", JsonValue::String(self.name.clone()));
        obj.insert("path", JsonValue::String(self.path.clone()));
        obj.insert("size_bytes", JsonValue::Int(self.size_bytes as i64));
        obj.insert("is_managed_copy", JsonValue::Bool(self.is_managed_copy));
        obj.insert("added_at", JsonValue::Int(self.added_at));
        obj
    }
}

impl TodoListGroup {
    pub fn from_json(v: &JsonValue) -> Option<Self> {
        let id = v.get("id")?.as_str()?.to_string();
        let name = v.get("name")?.as_str()?.to_string();
        Some(Self {
            id,
            name,
            position: json_str(v, "position", ""),
            collapsed: json_bool(v, "collapsed", false),
            created_at: json_i64(v, "created_at", 0),
        })
    }

    pub fn to_json(&self) -> JsonValue {
        let mut obj = JsonValue::object();
        obj.insert("id", JsonValue::String(self.id.clone()));
        obj.insert("name", JsonValue::String(self.name.clone()));
        obj.insert("position", JsonValue::String(self.position.clone()));
        obj.insert("collapsed", JsonValue::Bool(self.collapsed));
        obj.insert("created_at", JsonValue::Int(self.created_at));
        obj
    }
}

impl TodoList {
    pub fn from_json(v: &JsonValue) -> Option<Self> {
        let id = v.get("id")?.as_str()?.to_string();
        let name = v.get("name")?.as_str()?.to_string();
        Some(Self {
            id,
            name,
            color: json_str(v, "color", "blue"),
            icon: json_str(v, "icon", "list"),
            created_at: json_i64(v, "created_at", 0),
            position: json_str(v, "position", ""),
            theme_id: json_str(v, "theme_id", ""),
            sort_by: TodoSortBy::from_str_loose(&json_str(v, "sort_by", "default")),
            sort_asc: json_bool(v, "sort_asc", false),
            group_id: json_str(v, "group_id", ""),
            kanban_statuses: v
                .get("kanban_statuses")
                .and_then(|x| x.as_array())
                .map(|arr| arr.iter().filter_map(KanbanStatus::from_json).collect())
                .unwrap_or_default(),
        })
    }

    pub fn to_json(&self) -> JsonValue {
        let mut obj = JsonValue::object();
        obj.insert("id", JsonValue::String(self.id.clone()));
        obj.insert("name", JsonValue::String(self.name.clone()));
        obj.insert("color", JsonValue::String(self.color.clone()));
        obj.insert("icon", JsonValue::String(self.icon.clone()));
        obj.insert("created_at", JsonValue::Int(self.created_at));
        obj.insert("position", JsonValue::String(self.position.clone()));
        obj.insert("theme_id", JsonValue::String(self.theme_id.clone()));
        obj.insert(
            "sort_by",
            JsonValue::String(self.sort_by.as_str().to_string()),
        );
        obj.insert("sort_asc", JsonValue::Bool(self.sort_asc));
        obj.insert("group_id", JsonValue::String(self.group_id.clone()));
        obj.insert(
            "kanban_statuses",
            JsonValue::Array(
                self.kanban_statuses
                    .iter()
                    .map(KanbanStatus::to_json)
                    .collect(),
            ),
        );
        obj
    }
}

impl TodoTask {
    pub fn from_json(v: &JsonValue) -> Option<Self> {
        let id = v.get("id")?.as_str()?.to_string();
        let title = v.get("title")?.as_str()?.to_string();
        let list_id = json_str(v, "list_id", LIST_TASKS);
        let recurrence = RecurrenceRule::from_str_loose(&json_str(v, "recurrence", "none"));
        let recurrence_interval = json_u32(v, "recurrence_interval", 1).max(1);
        let recurrence_weekdays = v
            .get("recurrence_weekdays")
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_u64().and_then(|n| u8::try_from(n).ok()))
                    .collect()
            })
            .unwrap_or_default();
        let steps = v
            .get("steps")
            .and_then(|x| x.as_array())
            .map(|arr| arr.iter().filter_map(TodoStep::from_json).collect())
            .unwrap_or_default();
        let tags = v
            .get("tags")
            .and_then(|x| x.as_array())
            .map(|arr| {
                arr.iter()
                    .filter_map(|x| x.as_str().map(|s| s.to_string()))
                    .collect()
            })
            .unwrap_or_default();
        let completed_at = v.get("completed_at").and_then(|x| x.as_i64());
        let attachments = v
            .get("attachments")
            .and_then(|x| x.as_array())
            .map(TodoAttachment::from_json_seq)
            .unwrap_or_default();
        let completed = json_bool(v, "completed", false);
        let work_state = match v.get("work_state").and_then(|x| x.as_str()) {
            Some(raw) => WorkState::from_str_loose(raw),
            None => {
                if completed {
                    WorkState::Done
                } else {
                    WorkState::Todo
                }
            }
        };
        let ledger = v
            .get("ledger")
            .and_then(|x| x.as_array())
            .map(|arr| arr.iter().filter_map(TaskLedgerEntry::from_json).collect())
            .unwrap_or_default();

        Some(Self {
            id,
            list_id,
            title,
            note: json_str(v, "note", ""),
            completed,
            important: json_bool(v, "important", false),
            in_my_day: json_bool(v, "in_my_day", false),
            my_day_date: json_str(v, "my_day_date", ""),
            due_date: json_str(v, "due_date", ""),
            reminder_at: json_str(v, "reminder_at", ""),
            reminder_dismissed_at: json_str(v, "reminder_dismissed_at", ""),
            recurrence,
            recurrence_interval,
            recurrence_weekdays,
            assignee: json_str(v, "assignee", ""),
            steps,
            tags,
            attached_path: json_str(v, "attached_path", ""),
            source_app: json_str(v, "source_app", ""),
            created_at: json_i64(v, "created_at", 0),
            updated_at: json_i64(v, "updated_at", 0),
            completed_at,
            position: json_str(v, "position", ""),
            project_status_id: json_str(v, "project_status_id", ""),
            global_status_id: json_str(v, "global_status_id", ""),
            attachments,
            work_state,
            ledger,
            last_report_summary: json_str(v, "last_report_summary", ""),
            last_report_actor: json_str(v, "last_report_actor", ""),
            last_report_at: json_i64(v, "last_report_at", 0),
        })
    }

    pub fn to_json(&self) -> JsonValue {
        let mut obj = JsonValue::object();
        obj.insert("id", JsonValue::String(self.id.clone()));
        obj.insert("list_id", JsonValue::String(self.list_id.clone()));
        obj.insert("title", JsonValue::String(self.title.clone()));
        obj.insert("note", JsonValue::String(self.note.clone()));
        obj.insert("completed", JsonValue::Bool(self.completed));
        obj.insert("important", JsonValue::Bool(self.important));
        obj.insert("in_my_day", JsonValue::Bool(self.in_my_day));
        obj.insert("my_day_date", JsonValue::String(self.my_day_date.clone()));
        obj.insert("due_date", JsonValue::String(self.due_date.clone()));
        obj.insert("reminder_at", JsonValue::String(self.reminder_at.clone()));
        obj.insert(
            "reminder_dismissed_at",
            JsonValue::String(self.reminder_dismissed_at.clone()),
        );
        obj.insert(
            "recurrence",
            JsonValue::String(self.recurrence.as_str().to_string()),
        );
        obj.insert(
            "recurrence_interval",
            JsonValue::Int(self.recurrence_interval as i64),
        );
        obj.insert(
            "recurrence_weekdays",
            JsonValue::Array(
                self.recurrence_weekdays
                    .iter()
                    .map(|&d| JsonValue::Int(d as i64))
                    .collect(),
            ),
        );
        obj.insert("assignee", JsonValue::String(self.assignee.clone()));
        obj.insert(
            "steps",
            JsonValue::Array(self.steps.iter().map(TodoStep::to_json).collect()),
        );
        obj.insert(
            "tags",
            JsonValue::Array(
                self.tags
                    .iter()
                    .map(|t| JsonValue::String(t.clone()))
                    .collect(),
            ),
        );
        obj.insert(
            "attached_path",
            JsonValue::String(self.attached_path.clone()),
        );
        obj.insert("source_app", JsonValue::String(self.source_app.clone()));
        obj.insert("created_at", JsonValue::Int(self.created_at));
        obj.insert("updated_at", JsonValue::Int(self.updated_at));
        obj.insert(
            "completed_at",
            match self.completed_at {
                Some(ts) => JsonValue::Int(ts),
                None => JsonValue::Null,
            },
        );
        obj.insert("position", JsonValue::String(self.position.clone()));
        obj.insert(
            "project_status_id",
            JsonValue::String(self.project_status_id.clone()),
        );
        obj.insert(
            "global_status_id",
            JsonValue::String(self.global_status_id.clone()),
        );
        obj.insert(
            "attachments",
            JsonValue::Array(
                self.attachments
                    .iter()
                    .map(TodoAttachment::to_json)
                    .collect(),
            ),
        );
        obj.insert(
            "work_state",
            JsonValue::String(self.work_state.as_str().to_string()),
        );
        obj.insert(
            "ledger",
            JsonValue::Array(self.ledger.iter().map(TaskLedgerEntry::to_json).collect()),
        );
        obj.insert(
            "last_report_summary",
            JsonValue::String(self.last_report_summary.clone()),
        );
        obj.insert(
            "last_report_actor",
            JsonValue::String(self.last_report_actor.clone()),
        );
        obj.insert("last_report_at", JsonValue::Int(self.last_report_at));
        obj
    }
}

impl TodoDatabase {
    pub fn from_json(v: &JsonValue) -> Self {
        let schema_version = json_u32(v, "schema_version", TODO_SCHEMA_VERSION);
        let groups = v
            .get("groups")
            .and_then(|x| x.as_array())
            .map(|arr| arr.iter().filter_map(TodoListGroup::from_json).collect())
            .unwrap_or_default();
        let lists = v
            .get("lists")
            .and_then(|x| x.as_array())
            .map(|arr| arr.iter().filter_map(TodoList::from_json).collect())
            .unwrap_or_default();
        let tasks = v
            .get("tasks")
            .and_then(|x| x.as_array())
            .map(|arr| arr.iter().filter_map(TodoTask::from_json).collect())
            .unwrap_or_default();
        let mut view_prefs = BTreeMap::new();
        if let Some(JsonValue::Object(entries)) = v.get("view_prefs") {
            for (k, val) in entries {
                view_prefs.insert(k.clone(), ListViewPref::from_json(val));
            }
        }
        let global_kanban_statuses = v
            .get("global_kanban_statuses")
            .and_then(|x| x.as_array())
            .map(|arr| arr.iter().filter_map(KanbanStatus::from_json).collect())
            .unwrap_or_default();
        let kanban_done_collapsed_default = json_bool(v, "kanban_done_collapsed_default", true);
        Self {
            schema_version,
            groups,
            lists,
            tasks,
            view_prefs,
            global_kanban_statuses,
            kanban_done_collapsed_default,
        }
    }

    pub fn to_json(&self) -> JsonValue {
        let mut prefs = JsonValue::object();
        for (k, v) in &self.view_prefs {
            prefs.insert(k.clone(), v.to_json());
        }
        let mut obj = JsonValue::object();
        obj.insert("schema_version", JsonValue::Int(self.schema_version as i64));
        obj.insert(
            "groups",
            JsonValue::Array(self.groups.iter().map(TodoListGroup::to_json).collect()),
        );
        obj.insert(
            "lists",
            JsonValue::Array(self.lists.iter().map(TodoList::to_json).collect()),
        );
        obj.insert(
            "tasks",
            JsonValue::Array(self.tasks.iter().map(TodoTask::to_json).collect()),
        );
        obj.insert("view_prefs", prefs);
        obj.insert(
            "global_kanban_statuses",
            JsonValue::Array(
                self.global_kanban_statuses
                    .iter()
                    .map(KanbanStatus::to_json)
                    .collect(),
            ),
        );
        obj.insert(
            "kanban_done_collapsed_default",
            JsonValue::Bool(self.kanban_done_collapsed_default),
        );
        obj
    }
}

impl WalRecord {
    pub fn from_json(v: &JsonValue) -> Option<Self> {
        let op = v.get("op")?.as_str()?;
        match op {
            "upsert_group" => Some(Self::UpsertGroup {
                group: TodoListGroup::from_json(v.get("group")?)?,
            }),
            "delete_group" => Some(Self::DeleteGroup {
                group_id: v.get("group_id")?.as_str()?.to_string(),
            }),
            "upsert_list" => Some(Self::UpsertList {
                list: TodoList::from_json(v.get("list")?)?,
            }),
            "delete_list" => Some(Self::DeleteList {
                list_id: v.get("list_id")?.as_str()?.to_string(),
            }),
            "delete_list_with_tasks" => Some(Self::DeleteListWithTasks {
                list_id: v.get("list_id")?.as_str()?.to_string(),
                delete_tasks: json_bool(v, "delete_tasks", false),
            }),
            "upsert_task" => Some(Self::UpsertTask {
                task: TodoTask::from_json(v.get("task")?)?,
            }),
            "delete_task" => Some(Self::DeleteTask {
                task_id: v.get("task_id")?.as_str()?.to_string(),
            }),
            "upsert_view_pref" => Some(Self::UpsertViewPref {
                view_id: v.get("view_id")?.as_str()?.to_string(),
                pref: ListViewPref::from_json(v.get("pref")?),
            }),
            "upsert_board_statuses" => Some(Self::UpsertBoardStatuses {
                board_id: json_str(v, "board_id", ""),
                statuses: v
                    .get("statuses")
                    .and_then(|x| x.as_array())
                    .map(|arr| arr.iter().filter_map(KanbanStatus::from_json).collect())
                    .unwrap_or_default(),
            }),
            "set_kanban_done_collapsed_default" => Some(Self::SetKanbanDoneCollapsedDefault {
                collapsed: json_bool(v, "collapsed", true),
            }),
            "replace_all" => Some(Self::ReplaceAll {
                db: TodoDatabase::from_json(v.get("db")?),
            }),
            _ => None,
        }
    }

    pub fn to_json(&self) -> JsonValue {
        let mut obj = JsonValue::object();
        match self {
            Self::UpsertGroup { group } => {
                obj.insert("op", JsonValue::String("upsert_group".into()));
                obj.insert("group", group.to_json());
            }
            Self::DeleteGroup { group_id } => {
                obj.insert("op", JsonValue::String("delete_group".into()));
                obj.insert("group_id", JsonValue::String(group_id.clone()));
            }
            Self::UpsertList { list } => {
                obj.insert("op", JsonValue::String("upsert_list".into()));
                obj.insert("list", list.to_json());
            }
            Self::DeleteList { list_id } => {
                obj.insert("op", JsonValue::String("delete_list".into()));
                obj.insert("list_id", JsonValue::String(list_id.clone()));
            }
            Self::DeleteListWithTasks {
                list_id,
                delete_tasks,
            } => {
                obj.insert("op", JsonValue::String("delete_list_with_tasks".into()));
                obj.insert("list_id", JsonValue::String(list_id.clone()));
                obj.insert("delete_tasks", JsonValue::Bool(*delete_tasks));
            }
            Self::UpsertTask { task } => {
                obj.insert("op", JsonValue::String("upsert_task".into()));
                obj.insert("task", task.to_json());
            }
            Self::DeleteTask { task_id } => {
                obj.insert("op", JsonValue::String("delete_task".into()));
                obj.insert("task_id", JsonValue::String(task_id.clone()));
            }
            Self::UpsertViewPref { view_id, pref } => {
                obj.insert("op", JsonValue::String("upsert_view_pref".into()));
                obj.insert("view_id", JsonValue::String(view_id.clone()));
                obj.insert("pref", pref.to_json());
            }
            Self::UpsertBoardStatuses { board_id, statuses } => {
                obj.insert("op", JsonValue::String("upsert_board_statuses".into()));
                obj.insert("board_id", JsonValue::String(board_id.clone()));
                obj.insert(
                    "statuses",
                    JsonValue::Array(statuses.iter().map(KanbanStatus::to_json).collect()),
                );
            }
            Self::SetKanbanDoneCollapsedDefault { collapsed } => {
                obj.insert(
                    "op",
                    JsonValue::String("set_kanban_done_collapsed_default".into()),
                );
                obj.insert("collapsed", JsonValue::Bool(*collapsed));
            }
            Self::ReplaceAll { db } => {
                obj.insert("op", JsonValue::String("replace_all".into()));
                obj.insert("db", db.to_json());
            }
        }
        obj
    }
}
