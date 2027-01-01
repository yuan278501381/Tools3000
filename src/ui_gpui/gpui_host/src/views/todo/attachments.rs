// ─────────────────────────────────────────────────────────────────────────────
// todo/attachments.rs — To Do 本地文件拖放挂载、管理员 UIPI 穿透落点与系统选择器/剪贴板附件
//
// 职责：
//   1. 原生 OLE `.on_drop::<ExternalPaths>` 与管理员 UIPI 穿透桥（WM_DROPFILES）统一落点；
//   2. 已选中任务直接挂载附件，未选中任务时自动以首个拖入文件名建任务并挂载全部文件；
//   3. 系统文件选择器与剪贴板截图/文件附件异步桥接。
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

impl TodoAppView {
    pub(super) fn attach_dropped_paths(
        &mut self,
        task_id: &str,
        paths: &[PathBuf],
        cx: &mut Context<Self>,
    ) {
        let mut added = 0usize;
        for p in paths {
            if p.is_file()
                && self
                    .store
                    .add_local_file_attachment(task_id, p.as_path(), false)
                    .is_ok()
            {
                added += 1;
            }
        }
        if added > 0 {
            let cnt = added.to_string();
            self.status_notice = Some(i18n::tr_zh_fmt_str(
                "已拖拽挂载 {{count}} 个文件引用",
                &[("count", &cnt)],
            ));
            cx.notify();
        }
    }

    /// 统一外部文件拖放落点（原生 OLE `.on_drop::<ExternalPaths>` 与管理员 UIPI 穿透桥共享 SSOT）：
    /// - 若右侧详情面板已选中某条任务，直接附加至该任务；
    /// - 若尚未选中任务，以首个拖入文件名在当前清单快速建任务、选中打开详情并附加全部文件。
    pub(super) fn handle_external_dropped_paths(
        &mut self,
        paths: &[PathBuf],
        cx: &mut Context<Self>,
    ) {
        if paths.is_empty() {
            return;
        }
        if let Some(tid) = self.selected_task_id.clone() {
            self.attach_dropped_paths(&tid, paths, cx);
            return;
        }
        let valid_files: Vec<&PathBuf> = paths.iter().filter(|p| p.is_file()).collect();
        if valid_files.is_empty() {
            self.status_notice = Some(i18n::tr_zh_str(
                "暂仅支持拖放本地文件作为任务附件（不支持直接拖入文件夹）",
            ));
            cx.notify();
            return;
        }
        let first_name = valid_files[0]
            .file_name()
            .and_then(|n| n.to_str())
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| i18n::tr_zh_str("附件任务"));
        let title = if valid_files.len() == 1 {
            first_name
        } else {
            let cnt = valid_files.len().to_string();
            i18n::tr_zh_fmt_str(
                "{{name}} 等 {{count}} 个文件",
                &[("name", first_name.as_str()), ("count", cnt.as_str())],
            )
        };
        let target_list_id = match self.active_view.as_str() {
            LIST_MY_DAY | LIST_IMPORTANT | LIST_PLANNED | LIST_ASSIGNED | LIST_ATTENTION
            | LIST_ALL | LIST_COMPLETED => LIST_TASKS.to_string(),
            other => other.to_string(),
        };
        let due_date = if self.active_view == LIST_PLANNED {
            today_iso_date()
        } else {
            String::new()
        };
        let params = tools3000_todo_engine::QuickAddParams {
            title,
            list_id: target_list_id,
            in_my_day: self.active_view == LIST_MY_DAY,
            important: self.active_view == LIST_IMPORTANT,
            due_date,
            ..Default::default()
        };
        match self.store.add_task(params) {
            Ok(task) => {
                let new_tid = task.id.clone();
                if matches!(
                    self.active_view.as_str(),
                    LIST_COMPLETED | LIST_ASSIGNED | LIST_ATTENTION
                ) {
                    self.activate_view(LIST_TASKS, false, None, cx);
                } else if !self.search_query.trim().is_empty() {
                    let target = self.active_view.clone();
                    self.activate_view(target, false, None, cx);
                }
                self.selected_task_id = Some(new_tid.clone());
                self.detail_sync_dirty = true;
                self.attach_dropped_paths(&new_tid, paths, cx);
                let cnt = valid_files.len().to_string();
                self.status_notice = Some(i18n::tr_zh_fmt_str(
                    "已通过拖放创建任务并挂载 {{count}} 个文件引用",
                    &[("count", cnt.as_str())],
                ));
                cx.notify();
            }
            Err(e) => {
                self.report_store_error(&e);
                cx.notify();
            }
        }
    }

    pub(super) fn trigger_browse_attachment_files(
        &mut self,
        task_id: &str,
        cx: &mut Context<Self>,
    ) {
        if !is_ipc_connected() {
            self.status_notice = Some(i18n::tr_zh_str(
                "独立离线模式无法唤起系统文件选择器，可直接拖拽文件进任务详情",
            ));
            cx.notify();
            return;
        }
        let tid = task_id.to_string();
        let queue = self.async_outcomes.clone();
        call_rpc("todo", "todo.browseAttachmentFiles", json!({}), move |val| {
            let canceled = val
                .get("canceled")
                .or_else(|| val.get("cancelled"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            if canceled {
                return;
            }
            let mut paths: Vec<String> = val
                .get("selectedPaths")
                .or_else(|| val.get("paths"))
                .and_then(Value::as_array)
                .map(|arr| {
                    arr.iter()
                        .filter_map(Value::as_str)
                        .map(str::trim)
                        .filter(|s| !s.is_empty())
                        .map(String::from)
                        .collect()
                })
                .unwrap_or_default();
            if paths.is_empty()
                && let Some(single) = val
                    .get("selectedPath")
                    .or_else(|| val.get("path"))
                    .or_else(|| val.get("filePath"))
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
            {
                paths.push(single.to_string());
            }
            if !paths.is_empty() {
                Self::push_async_outcome(&queue, AsyncTodoOutcome::AttachmentsPicked(tid, paths));
            }
        });
        self.spawn_async_outcome_poller(cx, 6000);
    }

    pub(super) fn trigger_paste_clipboard_attachment(
        &mut self,
        task_id: &str,
        cx: &mut Context<Self>,
    ) {
        if !is_ipc_connected() {
            self.status_notice = Some(i18n::tr_zh_str("独立离线模式下暂不支持粘贴剪贴板位图"));
            cx.notify();
            return;
        }
        let tid = task_id.to_string();
        let queue = self.async_outcomes.clone();
        call_rpc(
            "todo",
            "todo.saveClipboardAttachment",
            json!({}),
            move |val| {
                let ok = val.get("success").and_then(Value::as_bool).unwrap_or(false);
                if ok {
                    let kind = val
                        .get("kind")
                        .and_then(Value::as_str)
                        .unwrap_or("files")
                        .to_string();
                    let paths: Vec<String> = val
                        .get("paths")
                        .and_then(Value::as_array)
                        .map(|arr| {
                            arr.iter()
                                .filter_map(Value::as_str)
                                .map(String::from)
                                .collect()
                        })
                        .unwrap_or_default();
                    Self::push_async_outcome(
                        &queue,
                        AsyncTodoOutcome::ClipboardAttachmentSaved(tid, kind, paths),
                    );
                } else {
                    Self::push_async_outcome(
                        &queue,
                        AsyncTodoOutcome::ToastError(i18n::tr_zh_str(
                            "剪贴板中未检测到截图或已复制的文件",
                        )),
                    );
                }
            },
        );
        self.spawn_async_outcome_poller(cx, 200);
    }
}
