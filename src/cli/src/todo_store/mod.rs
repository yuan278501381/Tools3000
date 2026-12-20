// ─────────────────────────────────────────────────────────────────────────────
// todo_store/mod.rs — 零外部依赖纯 Rust 待办 WAL 存储引擎（与 todo_engine 100% 字节级兼容）
//
// 职责:
//   - 与 src/ui_shared/todo_engine/src/{model.rs,store.rs} 共享同一磁盘格式
//     (todo.db.json + todo.wal.jsonl + todo.lock)，实现 CLI 与 GPUI To Do 窗口实时协同；
//   - 零 crates.io 依赖，复用 crate::json 与 Rust std + 轻量 Win32 GetLocalTime FFI；
//   - 跨进程独占锁 (todo.lock) + 外部变更自动重载合并 + 达阈值原子压实，确保多 Agent 并发写 0 丢失。
// ─────────────────────────────────────────────────────────────────────────────

mod codec;
mod datetime;
mod mutations;
mod queries;
mod types;
mod wal;

#[cfg(test)]
mod tests;

#[cfg(test)]
pub use datetime::now_unix_ms;
pub use datetime::{parse_repeat_days, truncate_single_line};
pub use types::{
    AddTaskRequest, GroupSummary, LedgerKind, LedgerReportRequest, ListSummary, NoteMutation,
    RecurrenceRule, TaskQueryFilter, TaskStatusFilter, TodoStoreError, TodoTask, UpdateTaskPatch,
    WorkState, LIST_ALL, LIST_COMPLETED,
};
pub use wal::{resolve_todo_data_dir, CliTodoStore};
