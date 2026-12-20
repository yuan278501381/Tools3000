// ─────────────────────────────────────────────────────────────────────────────
// kanban_store.rs — TodoStore 看板状态列管理与卡片流转排序扩展实现
// ─────────────────────────────────────────────────────────────────────────────

use crate::model::{
    default_kanban_statuses_with_done_collapsed, first_kanban_status_id_of_kind,
    first_open_kanban_status_id, now_unix_ms, resolve_effective_status_id, KanbanStatus,
    KanbanStatusKind, TodoDatabase, TodoTask, KANBAN_VIEW_MODE_KANBAN, KANBAN_VIEW_MODE_LIST,
    LIST_GLOBAL_BOARD,
};
use crate::store::{next_unique_id, TodoStore, WalRecord};

impl TodoStore {
    fn normalize_board_record_id(board_id: &str) -> String {
        let trimmed = board_id.trim();
        if trimmed.is_empty() || trimmed == LIST_GLOBAL_BOARD {
            String::new()
        } else {
            trimmed.to_string()
        }
    }

    pub(crate) fn list_statuses_in_db(db: &TodoDatabase, list_id: &str) -> Vec<KanbanStatus> {
        let done_collapsed = db.kanban_done_collapsed_default;
        db.lists
            .iter()
            .find(|l| l.id == list_id)
            .map(|l| {
                if l.kanban_statuses.is_empty() {
                    default_kanban_statuses_with_done_collapsed(done_collapsed)
                } else {
                    l.kanban_statuses.clone()
                }
            })
            .unwrap_or_else(|| default_kanban_statuses_with_done_collapsed(done_collapsed))
    }

    pub(crate) fn global_statuses_in_db(db: &TodoDatabase) -> Vec<KanbanStatus> {
        if db.global_kanban_statuses.is_empty() {
            default_kanban_statuses_with_done_collapsed(db.kanban_done_collapsed_default)
        } else {
            db.global_kanban_statuses.clone()
        }
    }

    /// 读取「已完成列默认收起为窄条」配置（默认 true）
    pub fn kanban_done_collapsed_default(&self) -> bool {
        self.db.kanban_done_collapsed_default
    }

    /// 更新「已完成列默认收起为窄条」配置，并同步更新全局看板与所有已有项目看板中的「已完成」列折叠态
    pub fn set_kanban_done_collapsed_default(&mut self, collapsed: bool) -> Result<(), String> {
        self.with_write_tx(|db| {
            let rec = WalRecord::SetKanbanDoneCollapsedDefault { collapsed };
            Self::apply_record_in_mem(db, rec.clone());
            Ok(((), vec![rec]))
        })
    }

    fn board_statuses_in_db(db: &TodoDatabase, record_board_id: &str) -> Vec<KanbanStatus> {
        if record_board_id.trim().is_empty() {
            Self::global_statuses_in_db(db)
        } else {
            Self::list_statuses_in_db(db, record_board_id)
        }
    }

    /// 完成勾选 ↔ 看板状态列双向联动：
    /// - 完成：项目状态与全局状态分别落到各自看板首个完成列（若存在）；
    /// - 取消完成：若当前落在完成列，则回到各自看板首个待处理/非完成列。
    pub(crate) fn sync_task_status_for_completed(
        task: &mut TodoTask,
        list_statuses: &[KanbanStatus],
        global_statuses: &[KanbanStatus],
    ) {
        if task.completed {
            if let Some(done_id) =
                first_kanban_status_id_of_kind(list_statuses, KanbanStatusKind::Done)
            {
                task.project_status_id = done_id;
            } else if task.project_status_id.trim().is_empty()
                || !list_statuses
                    .iter()
                    .any(|s| s.id == task.project_status_id.trim())
            {
                task.project_status_id = resolve_effective_status_id(task, list_statuses, false);
            }
            if let Some(done_id) =
                first_kanban_status_id_of_kind(global_statuses, KanbanStatusKind::Done)
            {
                task.global_status_id = done_id;
            } else if task.global_status_id.trim().is_empty()
                || !global_statuses
                    .iter()
                    .any(|s| s.id == task.global_status_id.trim())
            {
                task.global_status_id = resolve_effective_status_id(task, global_statuses, true);
            }
        } else {
            let stored_project = task.project_status_id.trim().to_string();
            if list_statuses
                .iter()
                .any(|s| s.id == stored_project && s.is_done())
            {
                if let Some(open_id) = first_open_kanban_status_id(list_statuses) {
                    task.project_status_id = open_id;
                }
            } else if stored_project.is_empty()
                || !list_statuses.iter().any(|s| s.id == stored_project)
            {
                task.project_status_id = resolve_effective_status_id(task, list_statuses, false);
            }
            let stored_global = task.global_status_id.trim().to_string();
            if global_statuses
                .iter()
                .any(|s| s.id == stored_global && s.is_done())
            {
                if let Some(open_id) = first_open_kanban_status_id(global_statuses) {
                    task.global_status_id = open_id;
                }
            } else if stored_global.is_empty()
                || !global_statuses.iter().any(|s| s.id == stored_global)
            {
                task.global_status_id = resolve_effective_status_id(task, global_statuses, true);
            }
        }
    }

    /// 项目看板有效状态列（旧数据/空配置自动回退默认三列）
    pub fn kanban_statuses_for_list(&self, list_id: &str) -> Vec<KanbanStatus> {
        Self::list_statuses_in_db(&self.db, list_id)
    }

    /// 全局看板有效状态列
    pub fn global_kanban_statuses(&self) -> Vec<KanbanStatus> {
        Self::global_statuses_in_db(&self.db)
    }

    /// 通用看板状态列读取：传入清单 ID 或 LIST_GLOBAL_BOARD/"" 读取全局看板
    pub fn board_statuses(&self, board_id: &str) -> Vec<KanbanStatus> {
        let record = Self::normalize_board_record_id(board_id);
        Self::board_statuses_in_db(&self.db, &record)
    }

    /// 读取视图显示模式（"list" 或 "kanban"）
    pub fn get_view_mode(&self, view_id: &str) -> String {
        match self.db.view_prefs.get(view_id) {
            Some(pref) if pref.view_mode.trim().eq_ignore_ascii_case(KANBAN_VIEW_MODE_KANBAN) => {
                KANBAN_VIEW_MODE_KANBAN.to_string()
            }
            _ => KANBAN_VIEW_MODE_LIST.to_string(),
        }
    }

    /// 持久化视图显示模式（列表/看板），与主题/排序偏好共享同一 view_prefs 条目
    pub fn set_view_mode(&mut self, view_id: &str, mode: &str) -> Result<(), String> {
        let vid = view_id.to_string();
        let normalized = if mode.trim().eq_ignore_ascii_case(KANBAN_VIEW_MODE_KANBAN) {
            KANBAN_VIEW_MODE_KANBAN
        } else {
            KANBAN_VIEW_MODE_LIST
        };
        self.with_write_tx(|db| {
            let pref = db.view_prefs.entry(vid.clone()).or_default();
            pref.view_mode = normalized.to_string();
            let cloned = pref.clone();
            Ok((
                (),
                vec![WalRecord::UpsertViewPref {
                    view_id: vid.clone(),
                    pref: cloned,
                }],
            ))
        })
    }

    /// 新增看板状态列（项目看板传入清单 ID，全局看板传入 LIST_GLOBAL_BOARD 或空串）
    pub fn add_kanban_status(
        &mut self,
        board_id: &str,
        name: &str,
        kind: Option<KanbanStatusKind>,
        color: &str,
    ) -> Result<KanbanStatus, String> {
        let record_board = Self::normalize_board_record_id(board_id);
        let clean_name = {
            let trimmed = name.trim();
            if trimmed.is_empty() {
                "新状态".to_string()
            } else {
                trimmed.to_string()
            }
        };
        let resolved_kind = kind.unwrap_or(KanbanStatusKind::Todo);
        let resolved_color = if color.trim().is_empty() {
            "blue".to_string()
        } else {
            color.trim().to_string()
        };
        self.with_write_tx(|db| {
            if !record_board.is_empty() && !db.lists.iter().any(|l| l.id == record_board) {
                return Err("kanban_board_not_found".to_string());
            }
            let mut statuses = Self::board_statuses_in_db(db, &record_board);
            let new_status = KanbanStatus {
                id: next_unique_id("ks"),
                name: clean_name.clone(),
                color: resolved_color.clone(),
                kind: resolved_kind,
                collapsed: false,
                created_at: now_unix_ms(),
            };
            statuses.push(new_status.clone());
            let rec = WalRecord::UpsertBoardStatuses {
                board_id: record_board.clone(),
                statuses,
            };
            Self::apply_record_in_mem(db, rec.clone());
            Ok((new_status, vec![rec]))
        })
    }

    pub fn rename_kanban_status(
        &mut self,
        board_id: &str,
        status_id: &str,
        new_name: &str,
    ) -> Result<Option<KanbanStatus>, String> {
        let clean = new_name.trim();
        if clean.is_empty() {
            return Err("kanban_status_name_empty".to_string());
        }
        let record_board = Self::normalize_board_record_id(board_id);
        let sid = status_id.to_string();
        let clean_owned = clean.to_string();
        self.with_write_tx(|db| {
            let mut statuses = Self::board_statuses_in_db(db, &record_board);
            let Some(status) = statuses.iter_mut().find(|s| s.id == sid) else {
                return Ok((None, Vec::new()));
            };
            status.name = clean_owned.clone();
            let updated = status.clone();
            let rec = WalRecord::UpsertBoardStatuses {
                board_id: record_board.clone(),
                statuses,
            };
            Self::apply_record_in_mem(db, rec.clone());
            Ok((Some(updated), vec![rec]))
        })
    }

    pub fn move_kanban_status(
        &mut self,
        board_id: &str,
        status_id: &str,
        delta: i32,
    ) -> Result<Vec<KanbanStatus>, String> {
        let record_board = Self::normalize_board_record_id(board_id);
        let sid = status_id.to_string();
        self.with_write_tx(|db| {
            let mut statuses = Self::board_statuses_in_db(db, &record_board);
            let Some(idx) = statuses.iter().position(|s| s.id == sid) else {
                return Ok((statuses, Vec::new()));
            };
            let new_idx = (idx as i32 + delta).clamp(0, statuses.len().saturating_sub(1) as i32) as usize;
            if new_idx == idx {
                return Ok((statuses, Vec::new()));
            }
            let moved = statuses.remove(idx);
            statuses.insert(new_idx, moved);
            let rec = WalRecord::UpsertBoardStatuses {
                board_id: record_board.clone(),
                statuses: statuses.clone(),
            };
            Self::apply_record_in_mem(db, rec.clone());
            Ok((statuses, vec![rec]))
        })
    }

    pub fn toggle_kanban_status_collapsed(
        &mut self,
        board_id: &str,
        status_id: &str,
    ) -> Result<Option<bool>, String> {
        let record_board = Self::normalize_board_record_id(board_id);
        let sid = status_id.to_string();
        self.with_write_tx(|db| {
            let mut statuses = Self::board_statuses_in_db(db, &record_board);
            let Some(status) = statuses.iter_mut().find(|s| s.id == sid) else {
                return Ok((None, Vec::new()));
            };
            status.collapsed = !status.collapsed;
            let collapsed = status.collapsed;
            let rec = WalRecord::UpsertBoardStatuses {
                board_id: record_board.clone(),
                statuses,
            };
            Self::apply_record_in_mem(db, rec.clone());
            Ok((Some(collapsed), vec![rec]))
        })
    }

    /// 修改看板状态列的语义标识色（如 blue / violet / amber / teal / rose / green / slate）
    pub fn set_kanban_status_color(
        &mut self,
        board_id: &str,
        status_id: &str,
        new_color: &str,
    ) -> Result<Option<KanbanStatus>, String> {
        let clean = new_color.trim();
        if clean.is_empty() {
            return Err("kanban_status_color_empty".to_string());
        }
        let record_board = Self::normalize_board_record_id(board_id);
        let sid = status_id.to_string();
        let clean_owned = clean.to_string();
        self.with_write_tx(|db| {
            let mut statuses = Self::board_statuses_in_db(db, &record_board);
            let Some(status) = statuses.iter_mut().find(|s| s.id == sid) else {
                return Ok((None, Vec::new()));
            };
            if status.color == clean_owned {
                return Ok((Some(status.clone()), Vec::new()));
            }
            status.color = clean_owned.clone();
            let updated = status.clone();
            let rec = WalRecord::UpsertBoardStatuses {
                board_id: record_board.clone(),
                statuses,
            };
            Self::apply_record_in_mem(db, rec.clone());
            Ok((Some(updated), vec![rec]))
        })
    }

    pub fn set_kanban_status_kind(
        &mut self,
        board_id: &str,
        status_id: &str,
        new_kind: KanbanStatusKind,
    ) -> Result<Option<KanbanStatus>, String> {
        let record_board = Self::normalize_board_record_id(board_id);
        let sid = status_id.to_string();
        let board_is_global = record_board.is_empty();
        self.with_write_tx(|db| {
            let mut statuses = Self::board_statuses_in_db(db, &record_board);
            let Some(status_idx) = statuses.iter().position(|s| s.id == sid) else {
                return Ok((None, Vec::new()));
            };
            let old_kind = statuses[status_idx].kind;
            if old_kind == new_kind {
                return Ok((Some(statuses[status_idx].clone()), Vec::new()));
            }
            let old_statuses_snapshot = statuses.clone();
            statuses[status_idx].kind = new_kind;
            let updated_status = statuses[status_idx].clone();
            let statuses_snapshot = statuses.clone();
            // 在应用新列语义前按旧状态解析受影响任务，避免完成态一致性回退导致漏判
            let affected: Vec<usize> = (0..db.tasks.len())
                .filter(|&idx| {
                    if !board_is_global && db.tasks[idx].list_id != record_board {
                        return false;
                    }
                    resolve_effective_status_id(&db.tasks[idx], &old_statuses_snapshot, board_is_global)
                        == sid
                })
                .collect();
            let status_rec = WalRecord::UpsertBoardStatuses {
                board_id: record_board.clone(),
                statuses: statuses_snapshot,
            };
            Self::apply_record_in_mem(db, status_rec.clone());
            let mut records = vec![status_rec];

            let now = now_unix_ms();
            let global_statuses = Self::global_statuses_in_db(db);
            let mut task_records = Vec::new();
            for idx in affected {
                let task_list_id = db.tasks[idx].list_id.clone();
                let mut changed = false;
                if new_kind == KanbanStatusKind::Done && !db.tasks[idx].completed {
                    db.tasks[idx].completed = true;
                    db.tasks[idx].completed_at = Some(now);
                    changed = true;
                    if board_is_global {
                        let list_statuses = Self::list_statuses_in_db(db, &task_list_id);
                        if let Some(done_id) =
                            first_kanban_status_id_of_kind(&list_statuses, KanbanStatusKind::Done)
                        {
                            db.tasks[idx].project_status_id = done_id;
                        }
                    } else if let Some(done_id) =
                        first_kanban_status_id_of_kind(&global_statuses, KanbanStatusKind::Done)
                    {
                        db.tasks[idx].global_status_id = done_id;
                    }
                } else if old_kind == KanbanStatusKind::Done
                    && new_kind != KanbanStatusKind::Done
                    && db.tasks[idx].completed
                {
                    db.tasks[idx].completed = false;
                    db.tasks[idx].completed_at = None;
                    changed = true;
                    if board_is_global {
                        let list_statuses = Self::list_statuses_in_db(db, &task_list_id);
                        if let Some(open_id) = first_open_kanban_status_id(&list_statuses) {
                            db.tasks[idx].project_status_id = open_id;
                        }
                    } else if let Some(open_id) =
                        first_open_kanban_status_id(&global_statuses)
                    {
                        db.tasks[idx].global_status_id = open_id;
                    }
                }
                if changed {
                    db.tasks[idx].updated_at = now;
                    let cloned = db.tasks[idx].clone();
                    task_records.push(WalRecord::UpsertTask { task: cloned });
                }
            }
            records.extend(task_records);
            Ok((Some(updated_status), records))
        })
    }

    /// 删除状态列（至少保留一列）；该列任务自动迁移到剩余列（优先同语义类型列，否则首列）
    pub fn delete_kanban_status(
        &mut self,
        board_id: &str,
        status_id: &str,
    ) -> Result<bool, String> {
        let record_board = Self::normalize_board_record_id(board_id);
        let sid = status_id.to_string();
        let board_is_global = record_board.is_empty();
        self.with_write_tx(|db| {
            let old_statuses = Self::board_statuses_in_db(db, &record_board);
            let Some(idx) = old_statuses.iter().position(|s| s.id == sid) else {
                return Ok((false, Vec::new()));
            };
            if old_statuses.len() <= 1 {
                return Err("kanban_status_last_column".to_string());
            }
            let deleted = old_statuses[idx].clone();
            let mut statuses = old_statuses.clone();
            statuses.remove(idx);
            let fallback = statuses
                .iter()
                .find(|s| s.kind == deleted.kind)
                .or_else(|| statuses.iter().find(|s| s.kind == KanbanStatusKind::Todo))
                .cloned()
                .or_else(|| statuses.first().cloned())
                .ok_or_else(|| "kanban_status_last_column".to_string())?;
            let status_rec = WalRecord::UpsertBoardStatuses {
                board_id: record_board.clone(),
                statuses,
            };
            Self::apply_record_in_mem(db, status_rec.clone());
            let mut records = vec![status_rec];
            let now = now_unix_ms();
            let mut affected = Vec::new();
            for idx in 0..db.tasks.len() {
                if !board_is_global && db.tasks[idx].list_id != record_board {
                    continue;
                }
                let eff = resolve_effective_status_id(&db.tasks[idx], &old_statuses, board_is_global);
                if eff == sid {
                    affected.push(idx);
                }
            }
            let global_statuses = Self::global_statuses_in_db(db);
            for idx in affected {
                let task_list_id = db.tasks[idx].list_id.clone();
                if board_is_global {
                    db.tasks[idx].global_status_id = fallback.id.clone();
                } else {
                    db.tasks[idx].project_status_id = fallback.id.clone();
                }
                // 若删除列与目标回退列的完成语义不同，同步完成勾选与另一块看板状态避免状态撕裂
                if fallback.is_done() && !db.tasks[idx].completed {
                    db.tasks[idx].completed = true;
                    db.tasks[idx].completed_at = Some(now);
                    if board_is_global {
                        let list_statuses = Self::list_statuses_in_db(db, &task_list_id);
                        if let Some(done_id) =
                            first_kanban_status_id_of_kind(&list_statuses, KanbanStatusKind::Done)
                        {
                            db.tasks[idx].project_status_id = done_id;
                        }
                    } else if let Some(done_id) =
                        first_kanban_status_id_of_kind(&global_statuses, KanbanStatusKind::Done)
                    {
                        db.tasks[idx].global_status_id = done_id;
                    }
                } else if !fallback.is_done() && deleted.is_done() && db.tasks[idx].completed {
                    db.tasks[idx].completed = false;
                    db.tasks[idx].completed_at = None;
                    if board_is_global {
                        let list_statuses = Self::list_statuses_in_db(db, &task_list_id);
                        if let Some(open_id) = first_open_kanban_status_id(&list_statuses) {
                            db.tasks[idx].project_status_id = open_id;
                        }
                    } else if let Some(open_id) = first_open_kanban_status_id(&global_statuses) {
                        db.tasks[idx].global_status_id = open_id;
                    }
                }
                db.tasks[idx].updated_at = now;
                let cloned = db.tasks[idx].clone();
                records.push(WalRecord::UpsertTask { task: cloned });
            }
            Ok((true, records))
        })
    }

    /// 拖动卡片跨列：更新项目看板或全局看板状态，并依据目标列语义联动 completed 完成勾选
    pub fn set_task_board_status(
        &mut self,
        task_id: &str,
        board_id: &str,
        status_id: &str,
    ) -> Result<Option<TodoTask>, String> {
        let tid = task_id.to_string();
        let record_board = Self::normalize_board_record_id(board_id);
        let status_id = status_id.trim().to_string();
        self.with_write_tx(|db| {
            let global_board = record_board.is_empty();
            let Some(task_idx) = db.tasks.iter().position(|t| t.id == tid) else {
                return Ok((None, Vec::new()));
            };
            let task_list_id = db.tasks[task_idx].list_id.clone();
            let target_statuses = if global_board {
                Self::global_statuses_in_db(db)
            } else {
                Self::list_statuses_in_db(db, &task_list_id)
            };
            let Some(target_status) = target_statuses.iter().find(|s| s.id == status_id).cloned() else {
                return Err("kanban_status_not_found".to_string());
            };
            let global_statuses = Self::global_statuses_in_db(db);
            let list_statuses = Self::list_statuses_in_db(db, &task_list_id);
            let target_is_done = target_status.kind == KanbanStatusKind::Done;
            let now = now_unix_ms();
            let task = &mut db.tasks[task_idx];
            if target_is_done {
                if !task.completed {
                    task.completed = true;
                    task.completed_at = Some(now);
                } else if task.completed_at.is_none() {
                    task.completed_at = Some(now);
                }
            } else if task.completed {
                task.completed = false;
                task.completed_at = None;
            }
            if global_board {
                task.global_status_id = target_status.id.clone();
                if target_is_done {
                    if let Some(done_id) =
                        first_kanban_status_id_of_kind(&list_statuses, KanbanStatusKind::Done)
                    {
                        task.project_status_id = done_id;
                    }
                } else {
                    let stored_project = task.project_status_id.trim().to_string();
                    if list_statuses
                        .iter()
                        .any(|s| s.id == stored_project && s.is_done())
                    {
                        if let Some(open_id) = first_open_kanban_status_id(&list_statuses) {
                            task.project_status_id = open_id;
                        }
                    } else if stored_project.is_empty() {
                        if let Some(open_id) = first_open_kanban_status_id(&list_statuses) {
                            task.project_status_id = open_id;
                        }
                    }
                }
            } else {
                task.project_status_id = target_status.id.clone();
                if target_is_done {
                    if let Some(done_id) =
                        first_kanban_status_id_of_kind(&global_statuses, KanbanStatusKind::Done)
                    {
                        task.global_status_id = done_id;
                    }
                } else {
                    let stored_global = task.global_status_id.trim().to_string();
                    if global_statuses
                        .iter()
                        .any(|s| s.id == stored_global && s.is_done())
                    {
                        if let Some(open_id) = first_open_kanban_status_id(&global_statuses) {
                            task.global_status_id = open_id;
                        }
                    } else if stored_global.is_empty() {
                        if let Some(open_id) = first_open_kanban_status_id(&global_statuses) {
                            task.global_status_id = open_id;
                        }
                    }
                }
            }
            task.updated_at = now;
            let updated = task.clone();
            Ok((
                Some(updated.clone()),
                vec![WalRecord::UpsertTask { task: updated }],
            ))
        })
    }

    /// 项目看板拖拽快捷入口
    pub fn set_task_project_status(
        &mut self,
        task_id: &str,
        list_id: &str,
        status_id: &str,
    ) -> Result<Option<TodoTask>, String> {
        self.set_task_board_status(task_id, list_id, status_id)
    }

    /// 全局看板拖拽快捷入口
    pub fn set_task_global_status(
        &mut self,
        task_id: &str,
        status_id: &str,
    ) -> Result<Option<TodoTask>, String> {
        self.set_task_board_status(task_id, LIST_GLOBAL_BOARD, status_id)
    }

    /// 看板卡片精准插位排序（支持同列上下拖拽排序，也支持跨列直接落到目标卡片之前）
    pub fn reorder_task_before(
        &mut self,
        task_id: &str,
        before_task_id: &str,
        board_id: &str,
        status_id: &str,
    ) -> Result<Option<TodoTask>, String> {
        let tid = task_id.trim().to_string();
        let before_tid = before_task_id.trim().to_string();
        if tid.is_empty() || before_tid.is_empty() || tid == before_tid {
            return Ok(self.get_task(&tid).cloned());
        }
        // 先确保任务归属目标看板状态列（并联动完成态）
        let moved = self.set_task_board_status(&tid, board_id, status_id)?;
        if moved.is_none() {
            return Ok(None);
        }
        let record_board = Self::normalize_board_record_id(board_id);
        let board_is_global = record_board.is_empty();
        let target_status = status_id.trim().to_string();
        self.with_write_tx(|db| {
            let statuses = Self::board_statuses_in_db(db, &record_board);
            let mut col_indices: Vec<usize> = (0..db.tasks.len())
                .filter(|&i| {
                    if !board_is_global && db.tasks[i].list_id != record_board {
                        return false;
                    }
                    resolve_effective_status_id(&db.tasks[i], &statuses, board_is_global)
                        == target_status
                })
                .collect();
            col_indices.sort_by(|&a, &b| {
                let ta = &db.tasks[a];
                let tb = &db.tasks[b];
                ta.position
                    .is_empty()
                    .cmp(&tb.position.is_empty())
                    .then_with(|| tb.position.cmp(&ta.position))
                    .then_with(|| tb.created_at.cmp(&ta.created_at))
            });
            let Some(src_pos) = col_indices.iter().position(|&i| db.tasks[i].id == tid) else {
                return Ok((None, Vec::new()));
            };
            let src_idx = col_indices.remove(src_pos);
            let dst_pos = col_indices
                .iter()
                .position(|&i| db.tasks[i].id == before_tid)
                .unwrap_or(col_indices.len());
            col_indices.insert(dst_pos, src_idx);

            let now = now_unix_ms();
            let total = col_indices.len();
            let mut records = Vec::new();
            for (rank, &task_idx) in col_indices.iter().enumerate() {
                // 使用降序字典序位置键（顶部最大、底部最小），与 query_tasks 降序位置排序兼容
                let next_pos = format!("k{:08}", (total - rank) * 100);
                if db.tasks[task_idx].position != next_pos {
                    db.tasks[task_idx].position = next_pos;
                    db.tasks[task_idx].updated_at = now;
                    records.push(WalRecord::UpsertTask {
                        task: db.tasks[task_idx].clone(),
                    });
                }
            }
            let updated = db.tasks.iter().find(|t| t.id == tid).cloned();
            Ok((updated, records))
        })
    }
}
