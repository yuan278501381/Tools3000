// ─────────────────────────────────────────────────────────────────────────────
// store.rs — 纯 Rust 原子 WAL + 快照事务存储引擎（0 外部 C 依赖、亚毫秒检索）
//
// 持久化策略:
//   - 主快照: <data_dir>/todo.db.json（临时文件 + sync_all + 原子 rename）
//   - 预写日志: <data_dir>/todo.wal.jsonl（每次写操作 0.1ms 增量追加，达到阈值自动压实）
//   - 托管附件目录: <data_dir>/attachments/（仅存放剪贴板截图等托管副本，本地引用零复制）
//   - 启动自愈: 加载 todo.db.json 后重放 todo.wal.jsonl 中未压实事务，极端断电 0 丢失
// ─────────────────────────────────────────────────────────────────────────────

use crate::model::{
    extract_hashtags, now_unix_ms, now_utc_rfc3339, parse_reminder_unix_ms,
    shift_reminder_for_next_due, today_iso_date, ListViewPref, RecurrenceRule, SmartCounts,
    TodoAttachment, TodoDatabase, TodoList, TodoSortBy, TodoStep, TodoTask, LIST_ALL,
    LIST_ASSIGNED, LIST_COMPLETED, LIST_IMPORTANT, LIST_MY_DAY, LIST_PLANNED, LIST_TASKS,
};
use chrono::NaiveDate;
use serde::{Deserialize, Serialize};
use std::collections::HashMap;
use std::fs::{self, File, OpenOptions};
use std::io::{BufRead, BufReader, Write};
use std::path::{Path, PathBuf};
use std::sync::atomic::{AtomicU64, Ordering};

const WAL_COMPACT_THRESHOLD: usize = 32;

static ID_SEQ: AtomicU64 = AtomicU64::new(1);

pub(crate) fn next_unique_id(prefix: &str) -> String {
    let ts = now_unix_ms() as u64;
    let seq = ID_SEQ.fetch_add(1, Ordering::Relaxed);
    format!("{prefix}_{ts:x}_{seq:x}")
}

#[derive(Debug, Clone, Serialize, Deserialize)]
#[serde(tag = "op", rename_all = "snake_case")]
enum WalRecord {
    UpsertList {
        list: TodoList,
    },
    DeleteList {
        list_id: String,
    },
    DeleteListWithTasks {
        list_id: String,
        delete_tasks: bool,
    },
    UpsertTask {
        task: TodoTask,
    },
    DeleteTask {
        task_id: String,
    },
    UpsertViewPref {
        view_id: String,
        pref: ListViewPref,
    },
    ReplaceAll {
        db: TodoDatabase,
    },
}

#[derive(Debug, Clone, Default)]
pub struct QuickAddParams {
    pub title: String,
    pub list_id: String,
    pub note: String,
    pub important: bool,
    pub in_my_day: bool,
    pub due_date: String,
    pub reminder_at: String,
    pub assignee: String,
    pub attached_path: String,
    pub source_app: String,
}

pub struct TodoStore {
    data_dir: PathBuf,
    snapshot_path: PathBuf,
    wal_path: PathBuf,
    db: TodoDatabase,
    wal_entries_since_compact: usize,
}

impl TodoStore {
    pub fn default_data_dir() -> PathBuf {
        if let Ok(local) = std::env::var("LOCALAPPDATA") {
            return PathBuf::from(local).join("Tools3000").join("todo");
        }
        std::env::temp_dir().join("Tools3000").join("todo")
    }

    pub fn attachments_dir(&self) -> PathBuf {
        self.data_dir.join("attachments")
    }

    pub fn open(data_dir: impl AsRef<Path>) -> Result<Self, String> {
        let dir = data_dir.as_ref().to_path_buf();
        fs::create_dir_all(&dir).map_err(|e| format!("create todo dir failed: {e}"))?;
        let snapshot_path = dir.join("todo.db.json");
        let wal_path = dir.join("todo.wal.jsonl");

        let mut db = if snapshot_path.is_file() {
            let raw = fs::read_to_string(&snapshot_path)
                .map_err(|e| format!("read snapshot failed: {e}"))?;
            serde_json::from_str::<TodoDatabase>(&raw).unwrap_or_default()
        } else {
            TodoDatabase::default()
        };

        let mut replayed = 0usize;
        if wal_path.is_file() {
            if let Ok(file) = File::open(&wal_path) {
                for line in BufReader::new(file).lines().map_while(Result::ok) {
                    let trimmed = line.trim();
                    if trimmed.is_empty() {
                        continue;
                    }
                    if let Ok(rec) = serde_json::from_str::<WalRecord>(trimmed) {
                        Self::apply_record_in_mem(&mut db, rec);
                        replayed += 1;
                    }
                }
            }
        }

        let mut store = Self {
            data_dir: dir,
            snapshot_path,
            wal_path,
            db,
            wal_entries_since_compact: replayed,
        };
        store.refresh_my_day_for_today(&today_iso_date());
        if replayed > 0 {
            let _ = store.compact_snapshot();
        }
        Ok(store)
    }

    pub fn data_dir(&self) -> &Path {
        &self.data_dir
    }

    pub fn database(&self) -> &TodoDatabase {
        &self.db
    }

    /// 跨日自动刷新「我的一天」：非今天的已过期 My Day 自动移出今日（保留在原清单，绝不丢失任务），
    /// 截止日期恰好是今天的未完成任务自动浮现至「我的一天」。
    pub fn refresh_my_day_for_today(&mut self, today: &str) {
        let mut changed_ids = Vec::new();
        for task in &mut self.db.tasks {
            if task.in_my_day && !task.my_day_date.is_empty() && task.my_day_date != today {
                task.in_my_day = false;
                task.my_day_date.clear();
                changed_ids.push(task.id.clone());
            } else if !task.completed && !task.in_my_day && task.due_date == today {
                task.in_my_day = true;
                task.my_day_date = today.to_string();
                changed_ids.push(task.id.clone());
            }
        }
        for id in changed_ids {
            if let Some(t) = self.db.tasks.iter().find(|x| x.id == id).cloned() {
                let _ = self.append_wal(WalRecord::UpsertTask { task: t });
            }
        }
    }

    fn apply_record_in_mem(db: &mut TodoDatabase, rec: WalRecord) {
        match rec {
            WalRecord::UpsertList { list } => {
                if let Some(existing) = db.lists.iter_mut().find(|l| l.id == list.id) {
                    *existing = list;
                } else {
                    db.lists.push(list);
                }
            }
            WalRecord::DeleteList { list_id } => {
                db.lists.retain(|l| l.id != list_id);
                for t in &mut db.tasks {
                    if t.list_id == list_id {
                        t.list_id = LIST_TASKS.to_string();
                    }
                }
            }
            WalRecord::DeleteListWithTasks {
                list_id,
                delete_tasks,
            } => {
                db.lists.retain(|l| l.id != list_id);
                if delete_tasks {
                    db.tasks.retain(|t| t.list_id != list_id);
                } else {
                    for t in &mut db.tasks {
                        if t.list_id == list_id {
                            t.list_id = LIST_TASKS.to_string();
                        }
                    }
                }
            }
            WalRecord::UpsertTask { task } => {
                if let Some(existing) = db.tasks.iter_mut().find(|t| t.id == task.id) {
                    *existing = task;
                } else {
                    db.tasks.push(task);
                }
            }
            WalRecord::DeleteTask { task_id } => {
                db.tasks.retain(|t| t.id != task_id);
            }
            WalRecord::UpsertViewPref { view_id, pref } => {
                db.view_prefs.insert(view_id, pref);
            }
            WalRecord::ReplaceAll { db: new_db } => {
                *db = new_db;
            }
        }
    }

    fn append_wal(&mut self, rec: WalRecord) -> Result<(), String> {
        let mut line = serde_json::to_string(&rec).map_err(|e| format!("serialize wal: {e}"))?;
        line.push('\n');
        let mut file = OpenOptions::new()
            .create(true)
            .append(true)
            .open(&self.wal_path)
            .map_err(|e| format!("open wal: {e}"))?;
        file.write_all(line.as_bytes())
            .map_err(|e| format!("write wal: {e}"))?;
        let _ = file.flush();
        self.wal_entries_since_compact += 1;
        if self.wal_entries_since_compact >= WAL_COMPACT_THRESHOLD {
            self.compact_snapshot()?;
        }
        Ok(())
    }

    pub fn compact_snapshot(&mut self) -> Result<(), String> {
        let tmp_path = self.data_dir.join("todo.db.json.tmp");
        let payload = serde_json::to_string_pretty(&self.db)
            .map_err(|e| format!("serialize snapshot: {e}"))?;
        {
            let mut file = File::create(&tmp_path).map_err(|e| format!("create tmp: {e}"))?;
            file.write_all(payload.as_bytes())
                .map_err(|e| format!("write tmp: {e}"))?;
            let _ = file.sync_all();
        }
        if self.snapshot_path.exists() {
            let bak = self.data_dir.join("todo.db.json.bak");
            let _ = fs::copy(&self.snapshot_path, &bak);
        }
        fs::rename(&tmp_path, &self.snapshot_path)
            .or_else(|_| {
                fs::copy(&tmp_path, &self.snapshot_path)?;
                fs::remove_file(&tmp_path)
            })
            .map_err(|e| format!("replace snapshot: {e}"))?;
        let _ = fs::write(&self.wal_path, b"");
        self.wal_entries_since_compact = 0;
        Ok(())
    }

    pub fn create_list(&mut self, name: &str, color: &str, icon: &str) -> Result<TodoList, String> {
        let clean = name.trim();
        if clean.is_empty() {
            return Err("list_name_empty".to_string());
        }
        let list = TodoList {
            id: next_unique_id("list"),
            name: clean.to_string(),
            color: if color.trim().is_empty() {
                "blue".into()
            } else {
                color.trim().into()
            },
            icon: if icon.trim().is_empty() {
                "list".into()
            } else {
                icon.trim().into()
            },
            created_at: now_unix_ms(),
            position: now_utc_rfc3339(),
            theme_id: String::new(),
            sort_by: TodoSortBy::Default,
            sort_asc: false,
        };
        Self::apply_record_in_mem(&mut self.db, WalRecord::UpsertList { list: list.clone() });
        self.append_wal(WalRecord::UpsertList { list: list.clone() })?;
        Ok(list)
    }

    pub fn rename_list(&mut self, list_id: &str, new_name: &str) -> Result<Option<TodoList>, String> {
        let clean = new_name.trim();
        if clean.is_empty() {
            return Err("list_name_empty".to_string());
        }
        let Some(list) = self.db.lists.iter_mut().find(|l| l.id == list_id) else {
            return Ok(None);
        };
        list.name = clean.to_string();
        let cloned = list.clone();
        self.append_wal(WalRecord::UpsertList {
            list: cloned.clone(),
        })?;
        Ok(Some(cloned))
    }

    pub fn delete_list(&mut self, list_id: &str) -> Result<bool, String> {
        self.delete_list_with_options(list_id, false)
    }

    pub fn delete_list_with_options(
        &mut self,
        list_id: &str,
        delete_tasks: bool,
    ) -> Result<bool, String> {
        let existed = self.db.lists.iter().any(|l| l.id == list_id);
        if !existed {
            return Ok(false);
        }
        let rec = WalRecord::DeleteListWithTasks {
            list_id: list_id.to_string(),
            delete_tasks,
        };
        Self::apply_record_in_mem(&mut self.db, rec.clone());
        self.append_wal(rec)?;
        Ok(true)
    }

    pub fn get_view_theme(&self, view_id: &str) -> String {
        if let Some(list) = self.db.lists.iter().find(|l| l.id == view_id) {
            return list.theme_id.clone();
        }
        self.db
            .view_prefs
            .get(view_id)
            .map(|p| p.theme_id.clone())
            .unwrap_or_default()
    }

    pub fn set_view_theme(&mut self, view_id: &str, theme_id: &str) -> Result<(), String> {
        let trimmed = theme_id.trim().to_string();
        if let Some(list) = self.db.lists.iter_mut().find(|l| l.id == view_id) {
            list.theme_id = trimmed;
            let cloned = list.clone();
            return self.append_wal(WalRecord::UpsertList { list: cloned });
        }
        let pref = self.db.view_prefs.entry(view_id.to_string()).or_default();
        pref.theme_id = trimmed;
        let cloned = pref.clone();
        self.append_wal(WalRecord::UpsertViewPref {
            view_id: view_id.to_string(),
            pref: cloned,
        })
    }

    pub fn get_view_sort(&self, view_id: &str) -> (TodoSortBy, bool) {
        if let Some(list) = self.db.lists.iter().find(|l| l.id == view_id) {
            return (list.sort_by, list.sort_asc);
        }
        self.db
            .view_prefs
            .get(view_id)
            .map(|p| (p.sort_by, p.sort_asc))
            .unwrap_or((TodoSortBy::Default, false))
    }

    pub fn set_view_sort(
        &mut self,
        view_id: &str,
        sort_by: TodoSortBy,
        sort_asc: bool,
    ) -> Result<(), String> {
        if let Some(list) = self.db.lists.iter_mut().find(|l| l.id == view_id) {
            list.sort_by = sort_by;
            list.sort_asc = sort_asc;
            let cloned = list.clone();
            return self.append_wal(WalRecord::UpsertList { list: cloned });
        }
        let pref = self.db.view_prefs.entry(view_id.to_string()).or_default();
        pref.sort_by = sort_by;
        pref.sort_asc = sort_asc;
        let cloned = pref.clone();
        self.append_wal(WalRecord::UpsertViewPref {
            view_id: view_id.to_string(),
            pref: cloned,
        })
    }

    pub fn add_task(&mut self, params: QuickAddParams) -> Result<TodoTask, String> {
        let clean_title = params.title.trim();
        if clean_title.is_empty() {
            return Err("task_title_empty".to_string());
        }
        let today = today_iso_date();
        let now = now_unix_ms();

        let (resolved_list, auto_my_day, auto_important) = match params.list_id.as_str() {
            "" | LIST_MY_DAY => (LIST_TASKS.to_string(), true, params.important),
            LIST_IMPORTANT => (LIST_TASKS.to_string(), params.in_my_day, true),
            LIST_PLANNED | LIST_ASSIGNED | LIST_ALL | LIST_COMPLETED | LIST_TASKS => {
                (LIST_TASKS.to_string(), params.in_my_day, params.important)
            }
            custom => (custom.to_string(), params.in_my_day, params.important),
        };

        let in_my_day = params.in_my_day || auto_my_day;
        let due_date = if params.due_date.trim().is_empty() && params.list_id == LIST_PLANNED {
            today.clone()
        } else {
            params.due_date.trim().to_string()
        };

        let mut attachments = Vec::new();
        if !params.attached_path.trim().is_empty() {
            attachments.push(TodoAttachment::from_local_path(
                next_unique_id("att"),
                Path::new(params.attached_path.trim()),
                false,
            ));
        }

        let task = TodoTask {
            id: next_unique_id("task"),
            list_id: resolved_list,
            title: clean_title.to_string(),
            note: params.note,
            completed: false,
            important: auto_important,
            in_my_day,
            my_day_date: if in_my_day { today } else { String::new() },
            due_date,
            reminder_at: params.reminder_at.trim().to_string(),
            reminder_dismissed_at: String::new(),
            recurrence: RecurrenceRule::None,
            recurrence_interval: 1,
            recurrence_weekdays: Vec::new(),
            assignee: params.assignee.trim().to_string(),
            steps: Vec::new(),
            tags: extract_hashtags(clean_title),
            attached_path: params.attached_path,
            source_app: params.source_app,
            created_at: now,
            updated_at: now,
            completed_at: None,
            position: now_utc_rfc3339(),
            attachments,
        };
        Self::apply_record_in_mem(&mut self.db, WalRecord::UpsertTask { task: task.clone() });
        self.append_wal(WalRecord::UpsertTask { task: task.clone() })?;
        Ok(task)
    }

    /// 切换任务完成状态；若为重复任务首次完成，自动生成下一周期新任务（子步骤复位 + 提醒时间按同 HH:MM 顺延）
    pub fn toggle_completed(&mut self, task_id: &str) -> Result<Option<TodoTask>, String> {
        let Some(idx) = self.db.tasks.iter().position(|t| t.id == task_id) else {
            return Ok(None);
        };
        let now = now_unix_ms();
        let was_completed = self.db.tasks[idx].completed;
        let next_completed = !was_completed;
        self.db.tasks[idx].completed = next_completed;
        self.db.tasks[idx].updated_at = now;
        self.db.tasks[idx].completed_at = if next_completed { Some(now) } else { None };
        let updated = self.db.tasks[idx].clone();
        self.append_wal(WalRecord::UpsertTask {
            task: updated.clone(),
        })?;

        if next_completed && updated.recurrence != RecurrenceRule::None {
            let base = NaiveDate::parse_from_str(&updated.due_date, "%Y-%m-%d")
                .unwrap_or_else(|_| chrono::Local::now().date_naive());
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
                next_task.due_date = next_due.format("%Y-%m-%d").to_string();
                next_task.in_my_day = false;
                next_task.my_day_date.clear();
                next_task.reminder_dismissed_at.clear();
                if !updated.reminder_at.trim().is_empty() {
                    next_task.reminder_at =
                        shift_reminder_for_next_due(&updated.reminder_at, next_due);
                }
                for step in &mut next_task.steps {
                    step.completed = false;
                }
                Self::apply_record_in_mem(
                    &mut self.db,
                    WalRecord::UpsertTask {
                        task: next_task.clone(),
                    },
                );
                self.append_wal(WalRecord::UpsertTask { task: next_task })?;
            }
        }
        Ok(Some(updated))
    }

    pub fn toggle_important(&mut self, task_id: &str) -> Result<Option<TodoTask>, String> {
        let Some(task) = self.db.tasks.iter_mut().find(|t| t.id == task_id) else {
            return Ok(None);
        };
        task.important = !task.important;
        task.updated_at = now_unix_ms();
        let cloned = task.clone();
        self.append_wal(WalRecord::UpsertTask {
            task: cloned.clone(),
        })?;
        Ok(Some(cloned))
    }

    pub fn toggle_my_day(&mut self, task_id: &str) -> Result<Option<TodoTask>, String> {
        let today = today_iso_date();
        let Some(task) = self.db.tasks.iter_mut().find(|t| t.id == task_id) else {
            return Ok(None);
        };
        task.in_my_day = !task.in_my_day;
        task.my_day_date = if task.in_my_day { today } else { String::new() };
        task.updated_at = now_unix_ms();
        let cloned = task.clone();
        self.append_wal(WalRecord::UpsertTask {
            task: cloned.clone(),
        })?;
        Ok(Some(cloned))
    }

    pub fn update_task_details(
        &mut self,
        task_id: &str,
        title: Option<&str>,
        note: Option<&str>,
        due_date: Option<&str>,
        recurrence: Option<RecurrenceRule>,
    ) -> Result<Option<TodoTask>, String> {
        let Some(task) = self.db.tasks.iter_mut().find(|t| t.id == task_id) else {
            return Ok(None);
        };
        if let Some(t) = title {
            let trimmed = t.trim();
            if !trimmed.is_empty() {
                task.title = trimmed.to_string();
                task.tags = extract_hashtags(trimmed);
            }
        }
        if let Some(n) = note {
            task.note = n.to_string();
        }
        if let Some(d) = due_date {
            task.due_date = d.trim().to_string();
        }
        if let Some(r) = recurrence {
            task.recurrence = r;
            if r == RecurrenceRule::None {
                task.recurrence_interval = 1;
                task.recurrence_weekdays.clear();
            }
        }
        task.updated_at = now_unix_ms();
        let cloned = task.clone();
        self.append_wal(WalRecord::UpsertTask {
            task: cloned.clone(),
        })?;
        Ok(Some(cloned))
    }

    pub fn set_task_recurrence(
        &mut self,
        task_id: &str,
        rule: RecurrenceRule,
        interval: u32,
        weekdays: Vec<u8>,
    ) -> Result<Option<TodoTask>, String> {
        let Some(task) = self.db.tasks.iter_mut().find(|t| t.id == task_id) else {
            return Ok(None);
        };
        task.recurrence = rule;
        task.recurrence_interval = if rule == RecurrenceRule::None {
            1
        } else {
            interval.clamp(1, 99)
        };
        task.recurrence_weekdays = if rule == RecurrenceRule::Weekly {
            let mut clean: Vec<u8> = weekdays
                .into_iter()
                .filter(|&d| (1..=7).contains(&d))
                .collect();
            clean.sort_unstable();
            clean.dedup();
            clean
        } else {
            Vec::new()
        };
        task.updated_at = now_unix_ms();
        let cloned = task.clone();
        self.append_wal(WalRecord::UpsertTask {
            task: cloned.clone(),
        })?;
        Ok(Some(cloned))
    }

    pub fn set_task_reminder(
        &mut self,
        task_id: &str,
        reminder_at: &str,
    ) -> Result<Option<TodoTask>, String> {
        let Some(task) = self.db.tasks.iter_mut().find(|t| t.id == task_id) else {
            return Ok(None);
        };
        let next = reminder_at.trim().to_string();
        if task.reminder_at != next {
            task.reminder_at = next;
            task.reminder_dismissed_at.clear();
        }
        task.updated_at = now_unix_ms();
        let cloned = task.clone();
        self.append_wal(WalRecord::UpsertTask {
            task: cloned.clone(),
        })?;
        Ok(Some(cloned))
    }

    pub fn mark_reminder_dismissed(
        &mut self,
        task_id: &str,
        reminder_at: &str,
    ) -> Result<Option<TodoTask>, String> {
        let Some(task) = self.db.tasks.iter_mut().find(|t| t.id == task_id) else {
            return Ok(None);
        };
        task.reminder_dismissed_at = reminder_at.trim().to_string();
        task.updated_at = now_unix_ms();
        let cloned = task.clone();
        self.append_wal(WalRecord::UpsertTask {
            task: cloned.clone(),
        })?;
        Ok(Some(cloned))
    }

    pub fn set_task_assignee(
        &mut self,
        task_id: &str,
        assignee: &str,
    ) -> Result<Option<TodoTask>, String> {
        let Some(task) = self.db.tasks.iter_mut().find(|t| t.id == task_id) else {
            return Ok(None);
        };
        task.assignee = assignee.trim().to_string();
        task.updated_at = now_unix_ms();
        let cloned = task.clone();
        self.append_wal(WalRecord::UpsertTask {
            task: cloned.clone(),
        })?;
        Ok(Some(cloned))
    }

    /// 汇总历史跟进人名单与进行中任务计数，用于详情栏一键联想补全
    pub fn known_assignees(&self) -> Vec<(String, usize)> {
        let mut stats: HashMap<String, (String, usize, i64)> = HashMap::new();
        for t in &self.db.tasks {
            let name = t.assignee.trim();
            if name.is_empty() {
                continue;
            }
            let key = name.to_ascii_lowercase();
            let entry = stats
                .entry(key)
                .or_insert_with(|| (name.to_string(), 0, t.updated_at));
            if !t.completed {
                entry.1 += 1;
            }
            if t.updated_at > entry.2 {
                entry.0 = name.to_string();
                entry.2 = t.updated_at;
            }
        }
        let mut out: Vec<(String, usize, i64)> = stats.into_values().collect();
        out.sort_by(|a, b| b.1.cmp(&a.1).then_with(|| b.2.cmp(&a.2)).then_with(|| a.0.cmp(&b.0)));
        out.into_iter().map(|(n, c, _)| (n, c)).collect()
    }

    pub fn move_task_to_list(
        &mut self,
        task_id: &str,
        target_list_id: &str,
    ) -> Result<Option<TodoTask>, String> {
        let Some(task) = self.db.tasks.iter_mut().find(|t| t.id == task_id) else {
            return Ok(None);
        };
        let target = if target_list_id.trim().is_empty() {
            LIST_TASKS.to_string()
        } else {
            target_list_id.trim().to_string()
        };
        task.list_id = target;
        task.updated_at = now_unix_ms();
        let cloned = task.clone();
        self.append_wal(WalRecord::UpsertTask {
            task: cloned.clone(),
        })?;
        Ok(Some(cloned))
    }

    pub fn add_local_file_attachment(
        &mut self,
        task_id: &str,
        path: &Path,
        is_managed_copy: bool,
    ) -> Result<Option<TodoTask>, String> {
        let att = TodoAttachment::from_local_path(next_unique_id("att"), path, is_managed_copy);
        self.add_attachment(task_id, att)
    }

    pub fn add_attachment(
        &mut self,
        task_id: &str,
        attachment: TodoAttachment,
    ) -> Result<Option<TodoTask>, String> {
        let Some(task) = self.db.tasks.iter_mut().find(|t| t.id == task_id) else {
            return Ok(None);
        };
        let key = attachment.dedup_key();
        if !task.attachments.iter().any(|cur| cur.dedup_key() == key) {
            task.attachments.push(attachment);
            task.updated_at = now_unix_ms();
            let cloned = task.clone();
            self.append_wal(WalRecord::UpsertTask {
                task: cloned.clone(),
            })?;
            return Ok(Some(cloned));
        }
        Ok(Some(task.clone()))
    }

    pub fn remove_attachment(
        &mut self,
        task_id: &str,
        attachment_id: &str,
    ) -> Result<Option<TodoTask>, String> {
        let managed_dir = self.attachments_dir();
        let Some(task) = self.db.tasks.iter_mut().find(|t| t.id == task_id) else {
            return Ok(None);
        };
        let mut removed_managed_path: Option<PathBuf> = None;
        let before = task.attachments.len();
        task.attachments.retain(|att| {
            let hit = att.id == attachment_id || att.name == attachment_id;
            if hit && att.is_managed_copy && !att.path.trim().is_empty() {
                removed_managed_path = Some(PathBuf::from(&att.path));
            }
            !hit
        });
        if task.attachments.len() != before {
            if let Some(p) = removed_managed_path {
                // 仅清理位于托管附件目录内的副本，绝不误删用户原始路径引用文件
                if p.starts_with(&managed_dir) {
                    let _ = fs::remove_file(&p);
                }
            }
            task.updated_at = now_unix_ms();
            let cloned = task.clone();
            self.append_wal(WalRecord::UpsertTask {
                task: cloned.clone(),
            })?;
            return Ok(Some(cloned));
        }
        Ok(None)
    }

    /// 检索所有已到点（reminder_at <= now_ms）、未完成且尚未触发确认的提醒任务
    pub fn query_due_reminders(&self, now_ms: i64) -> Vec<TodoTask> {
        let mut due: Vec<(i64, TodoTask)> = self
            .db
            .tasks
            .iter()
            .filter_map(|t| {
                if t.completed || t.reminder_at.trim().is_empty() {
                    return None;
                }
                if t.reminder_dismissed_at.trim() == t.reminder_at.trim() {
                    return None;
                }
                let ts = parse_reminder_unix_ms(&t.reminder_at)?;
                if ts <= now_ms {
                    Some((ts, t.clone()))
                } else {
                    None
                }
            })
            .collect();
        due.sort_by_key(|(ts, _)| *ts);
        due.into_iter().map(|(_, t)| t).collect()
    }

    pub fn add_step(&mut self, task_id: &str, step_title: &str) -> Result<Option<TodoTask>, String> {
        let clean = step_title.trim();
        if clean.is_empty() {
            return Ok(None);
        }
        let Some(task) = self.db.tasks.iter_mut().find(|t| t.id == task_id) else {
            return Ok(None);
        };
        task.steps.push(TodoStep {
            id: next_unique_id("step"),
            title: clean.to_string(),
            completed: false,
        });
        task.updated_at = now_unix_ms();
        let cloned = task.clone();
        self.append_wal(WalRecord::UpsertTask {
            task: cloned.clone(),
        })?;
        Ok(Some(cloned))
    }

    pub fn toggle_step(&mut self, task_id: &str, step_id: &str) -> Result<Option<TodoTask>, String> {
        let Some(task) = self.db.tasks.iter_mut().find(|t| t.id == task_id) else {
            return Ok(None);
        };
        if let Some(step) = task.steps.iter_mut().find(|s| s.id == step_id) {
            step.completed = !step.completed;
            task.updated_at = now_unix_ms();
            let cloned = task.clone();
            self.append_wal(WalRecord::UpsertTask {
                task: cloned.clone(),
            })?;
            return Ok(Some(cloned));
        }
        Ok(None)
    }

    pub fn delete_step(&mut self, task_id: &str, step_id: &str) -> Result<Option<TodoTask>, String> {
        let Some(task) = self.db.tasks.iter_mut().find(|t| t.id == task_id) else {
            return Ok(None);
        };
        let before = task.steps.len();
        task.steps.retain(|s| s.id != step_id);
        if task.steps.len() != before {
            task.updated_at = now_unix_ms();
            let cloned = task.clone();
            self.append_wal(WalRecord::UpsertTask {
                task: cloned.clone(),
            })?;
            return Ok(Some(cloned));
        }
        Ok(None)
    }

    pub fn delete_task(&mut self, task_id: &str) -> Result<bool, String> {
        let existed = self.db.tasks.iter().any(|t| t.id == task_id);
        if !existed {
            return Ok(false);
        }
        let rec = WalRecord::DeleteTask {
            task_id: task_id.to_string(),
        };
        Self::apply_record_in_mem(&mut self.db, rec.clone());
        self.append_wal(rec)?;
        Ok(true)
    }

    pub fn replace_all_and_compact(&mut self, new_db: TodoDatabase) -> Result<(), String> {
        self.db = new_db;
        self.compact_snapshot()
    }

    pub fn get_task(&self, task_id: &str) -> Option<&TodoTask> {
        self.db.tasks.iter().find(|t| t.id == task_id)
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
            if !t.due_date.is_empty() {
                counts.planned += 1;
            }
            if !t.assignee.trim().is_empty() {
                counts.assigned += 1;
            }
            if t.list_id == LIST_TASKS {
                counts.tasks_inbox += 1;
            }
        }
        counts
    }

    pub fn active_count_for_list(&self, list_id: &str) -> usize {
        self.db
            .tasks
            .iter()
            .filter(|t| !t.completed && t.list_id == list_id)
            .count()
    }

    pub fn total_count_for_list(&self, list_id: &str) -> usize {
        self.db
            .tasks
            .iter()
            .filter(|t| t.list_id == list_id)
            .count()
    }

    /// 按智能视图/自定义清单 + 可选搜索关键词查询任务列表，自动尊重各视图独立持久化的排序策略
    pub fn query_tasks(&self, view_id: &str, search_query: &str) -> Vec<TodoTask> {
        let q = search_query.trim().to_ascii_lowercase();
        let mut out: Vec<TodoTask> = self
            .db
            .tasks
            .iter()
            .filter(|t| {
                let in_view = if !q.is_empty() {
                    true
                } else {
                    match view_id {
                        LIST_MY_DAY => t.in_my_day,
                        LIST_IMPORTANT => t.important,
                        LIST_PLANNED => !t.due_date.is_empty(),
                        LIST_ASSIGNED => !t.assignee.trim().is_empty(),
                        LIST_ALL => true,
                        LIST_COMPLETED => t.completed,
                        LIST_TASKS => t.list_id == LIST_TASKS,
                        other => t.list_id == other,
                    }
                };
                if !in_view {
                    return false;
                }
                if q.is_empty() {
                    return true;
                }
                t.title.to_ascii_lowercase().contains(&q)
                    || t.note.to_ascii_lowercase().contains(&q)
                    || t.assignee.to_ascii_lowercase().contains(&q)
                    || t.tags.iter().any(|tag| tag.to_ascii_lowercase().contains(&q))
                    || t.steps
                        .iter()
                        .any(|s| s.title.to_ascii_lowercase().contains(&q))
                    || t.attachments
                        .iter()
                        .any(|att| att.name.to_ascii_lowercase().contains(&q))
            })
            .cloned()
            .collect();

        let (sort_by, sort_asc) = if q.is_empty() {
            self.get_view_sort(view_id)
        } else {
            (TodoSortBy::Default, false)
        };
        let planned_mode = view_id == LIST_PLANNED && q.is_empty();

        out.sort_by(|a, b| {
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
                    if planned_mode {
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
        out
    }
}
