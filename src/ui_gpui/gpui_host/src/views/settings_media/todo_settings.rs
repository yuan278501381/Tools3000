// ─────────────────────────────────────────────────────────────────────────────
// settings_media/todo_settings.rs — 待办清单本地数据库工作台 (todo)
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
use crate::views::todo::backup_export::{
    build_current_period_summary_markdown, ensure_todo_backup_dir,
    export_todo_database_markdown_file, open_or_reveal_path_with_host, todo_backup_dir,
};
use tools3000_todo_engine::{export_to_markdown, QuickAddParams, TodoStore, TodoSummaryPeriod};

impl SettingsAppView {
    pub(in crate::views::settings_view) fn quick_add_todo_task(
        &mut self,
        title: &str,
        cx: &mut Context<Self>,
    ) {
        let trimmed = title.trim();
        if trimmed.is_empty() {
            return;
        }
        match TodoStore::open(TodoStore::default_data_dir()) {
            Ok(mut store) => {
                let res = store.add_task(QuickAddParams {
                    title: trimmed.to_string(),
                    list_id: LIST_MY_DAY.to_string(),
                    in_my_day: true,
                    ..Default::default()
                });
                match res {
                    Ok(_) => {
                        self.refresh_todo_local_state();
                        self.toast_text = Some((
                            fmt_bilingual(
                                "已添加至「我的一天」：{{title}}",
                                "Added to My Day: {{title}}",
                                &[("title", trimmed)],
                            ),
                            false,
                        ));
                    }
                    Err(e) => {
                        let es = e.to_string();
                        self.toast_text = Some((
                            fmt_bilingual(
                                "写入待办失败：{{err}}",
                                "Failed to save task: {{err}}",
                                &[("err", es.as_str())],
                            ),
                            true,
                        ));
                    }
                }
            }
            Err(e) => {
                let es = e.to_string();
                self.toast_text = Some((
                    fmt_bilingual(
                        "无法打开待办存储：{{err}}",
                        "Failed to open To Do storage: {{err}}",
                        &[("err", es.as_str())],
                    ),
                    true,
                ));
            }
        }
        cx.notify();
    }

    fn open_todo_backup_path(
        &mut self,
        target: &Path,
        reveal_file: bool,
        success_msg: String,
        cx: &mut Context<Self>,
    ) {
        let q = self.pending_toasts.clone();
        let dirty = self.async_dirty.clone();
        let ok_msg = success_msg.clone();
        match open_or_reveal_path_with_host("settings", target, reveal_file, move |ok| {
            let msg = if ok {
                (ok_msg, false)
            } else {
                (i18n::tr_zh_str("打开待办备份目录失败"), true)
            };
            if let Ok(mut g) = q.lock() {
                g.push(msg);
            }
            dirty.store(true, Ordering::Release);
        }) {
            Ok(true) => {}
            Ok(false) => {
                self.toast_text = Some((success_msg, false));
            }
            Err(err) => {
                self.toast_text = Some((err, true));
            }
        }
        cx.notify();
    }

    fn settings_open_todo_backup_dir(&mut self, cx: &mut Context<Self>) {
        match ensure_todo_backup_dir() {
            Ok(dir) => {
                self.open_todo_backup_path(
                    &dir,
                    false,
                    i18n::tr_zh_str("已打开待办备份目录"),
                    cx,
                );
            }
            Err(err) => {
                self.toast_text = Some((
                    i18n::tr_zh_fmt_str("导出 Markdown 失败：{{err}}", &[("err", err.as_str())]),
                    true,
                ));
                cx.notify();
            }
        }
    }

    fn settings_export_todo_markdown(&mut self, cx: &mut Context<Self>) {
        match TodoStore::open(TodoStore::default_data_dir()) {
            Ok(store) => match export_todo_database_markdown_file(store.database()) {
                Ok(path) => {
                    let p = path.display().to_string();
                    self.todo_last_export_path = Some(path);
                    self.toast_text = Some((
                        i18n::tr_zh_fmt_str("已导出全库至 {{path}}", &[("path", p.as_str())]),
                        false,
                    ));
                }
                Err(err) => {
                    self.toast_text = Some((
                        i18n::tr_zh_fmt_str(
                            "导出 Markdown 失败：{{err}}",
                            &[("err", err.as_str())],
                        ),
                        true,
                    ));
                }
            },
            Err(err) => {
                let es = err.to_string();
                self.toast_text = Some((
                    i18n::tr_zh_fmt_str("读取待办存储失败：{{err}}", &[("err", es.as_str())]),
                    true,
                ));
            }
        }
        cx.notify();
    }

    fn settings_copy_todo_period_summary(
        &mut self,
        period: TodoSummaryPeriod,
        cx: &mut Context<Self>,
    ) {
        match TodoStore::open(TodoStore::default_data_dir()) {
            Ok(store) => {
                let md = build_current_period_summary_markdown(store.database(), period);
                cx.write_to_clipboard(ClipboardItem::new_string(md.clone()));
                if is_ipc_connected() {
                    call_rpc("settings", "todo.copyText", json!({ "text": md }), |_| {});
                }
                let msg = match period {
                    TodoSummaryPeriod::ThisWeek => {
                        i18n::tr_zh_str("已复制本周待办总结 (Markdown)，可直接粘贴给 AI 生成周报")
                    }
                    TodoSummaryPeriod::ThisMonth => {
                        i18n::tr_zh_str("已复制本月待办总结 (Markdown)，可直接粘贴给 AI 生成月报")
                    }
                };
                self.toast_text = Some((msg, false));
            }
            Err(err) => {
                let es = err.to_string();
                self.toast_text = Some((
                    i18n::tr_zh_fmt_str("读取待办存储失败：{{err}}", &[("err", es.as_str())]),
                    true,
                ));
            }
        }
        cx.notify();
    }

    fn settings_copy_todo_full_markdown(&mut self, cx: &mut Context<Self>) {
        match TodoStore::open(TodoStore::default_data_dir()) {
            Ok(store) => {
                let md = export_to_markdown(store.database());
                cx.write_to_clipboard(ClipboardItem::new_string(md.clone()));
                if is_ipc_connected() {
                    call_rpc("settings", "todo.copyText", json!({ "text": md }), |_| {});
                }
                self.toast_text = Some((
                    i18n::tr_zh_str("已复制全库待办 Markdown 到剪贴板"),
                    false,
                ));
            }
            Err(err) => {
                let es = err.to_string();
                self.toast_text = Some((
                    i18n::tr_zh_fmt_str("读取待办存储失败：{{err}}", &[("err", es.as_str())]),
                    true,
                ));
            }
        }
        cx.notify();
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 1. 待办清单工作台 (todo) — 本地独立数据库 + 快速录入 + Microsoft To Do 双通道导入
    // ═══════════════════════════════════════════════════════════════════════════
    pub(in crate::views::settings_view) fn render_todo_page(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        _window: &mut Window,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let (my_day, important, planned, completed) = self.todo_counts;
        let backup_dir_str = todo_backup_dir().display().to_string();
        let backup_dir_tip = SharedString::from(backup_dir_str.clone());
        let backup_dir_display = ltr_isolate(&backup_dir_str);

        v_flex()
            .gap(px(14.0))
            .child(
                gradient_hero_card(pal).child(
                    h_dir()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .flex_wrap()
                        .gap(px(12.0))
                        .child(
                            v_flex()
                                .flex_1()
                                .min_w_0()
                                .gap(px(2.5))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .child(i18n::tr_zh_str("Tools3000 原生待办清单 (To Do)")),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_str("本地独立数据库、秒启零丢数据，支持固定到 Windows 任务栏与多清单高效管理")),
                                ),
                        )
                        .child(
                            h_dir()
                                .flex_shrink_0()
                                .gap(px(6.0))
                                .child(
                                    std_button("todo-refresh-local", i18n::tr_zh_str("刷新统计"), BTN_H_STANDARD)
                                        .outline()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon("refresh-cw"))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.refresh_todo_local_state();
                                            cx.notify();
                                        })),
                                )
                                .child(
                                    std_button(
                                        "todo-open-standalone",
                                        i18n::tr_zh_str("打开独立待办窗口"),
                                        BTN_H_STANDARD,
                                    )
                                    .primary()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("external-link"))
                                    .on_click(|_, _, _| {
                                        push_host_command(HostUiCommand::ShowTodo {
                                            view: None,
                                            task_id: None,
                                        });
                                    }),
                                ),
                        ),
                ),
            )
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row_dir())
                    .gap(px(10.0))
                    .children(
                        [
                            (i18n::tr_zh_str("我的一天"), my_day, LIST_MY_DAY, "sun", true),
                            (i18n::tr_zh_str("重要任务"), important, LIST_IMPORTANT, "star", false),
                            (i18n::tr_zh_str("已计划日程"), planned, LIST_PLANNED, "calendar", false),
                            (i18n::tr_zh_str("已完成归档"), completed, LIST_COMPLETED, "square-check", false),
                        ]
                        .into_iter()
                        .map(|(lbl, count, view_id, ic, accent)| {
                            let target_view = view_id.to_string();
                            v_flex()
                                .id(SharedString::from(format!("todo-stat-{view_id}")))
                                .flex_1()
                                .p(px(13.0))
                                .rounded(px(R_CARD))
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_subtle)
                                .hover(move |s| s.bg(pal.wash).border_color(pal.border_strong))
                                .cursor_pointer()
                                .gap(px(6.0))
                                .on_click(move |_, _, _| {
                                    push_host_command(HostUiCommand::ShowTodo {
                                        view: Some(target_view.clone()),
                                        task_id: None,
                                    });
                                })
                                .child(
                                    h_dir()
                                        .items_center()
                                        .justify_between()
                                        .child(lucide_svg(ic, 14.5).text_color(if accent {
                                            pal.accent_text
                                        } else {
                                            pal.text_muted
                                        }))
                                        .child(
                                            lucide_svg("arrow-up-right", 13.0)
                                                .text_color(pal.text_muted),
                                        ),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_DISPLAY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(if accent {
                                            pal.accent_text
                                        } else {
                                            pal.text_primary
                                        })
                                        .child(count.to_string()),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(lbl),
                                )
                        }),
                    ),
            )
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                            .font_weight(FontWeight::SEMIBOLD)
                            .child(i18n::tr_zh_str("快速录入待办至「我的一天」")),
                    )
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(
                                        crate::ui_primitives::t3k_input(
                                            self.lazy_input(super::LazyInputSlot::TodoQuickAdd),
                                            BTN_H_STANDARD,
                                        )
                                        .cleanable(true),
                                    ),
                            )
                            .child(
                                std_button("todo-quick-add-btn", i18n::tr_zh_str("添加"), BTN_H_STANDARD)
                                    .outline()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("plus"))
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        let raw = this
                                            .lazy_input(super::LazyInputSlot::TodoQuickAdd)
                                            .read(cx)
                                            .value()
                                            .trim()
                                            .to_string();
                                        if raw.is_empty() {
                                            this.toast_text = Some((
                                                i18n::tr_zh_str("请输入待办事项标题后再点击添加"),
                                                true,
                                            ));
                                            cx.notify();
                                            return;
                                        }
                                        this.quick_add_todo_task(&raw, cx);
                                        this.lazy_input(super::LazyInputSlot::TodoQuickAdd)
                                            .update(cx, |s, cx| s.set_value("", window, cx));
                                    })),
                            ),
                    ),
            )
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("备份目录与 AI 总结导出")),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("本地数据与 Markdown 备份均安全存放在当前待办数据目录，可一键跳转拿取历史文件，或直接复制结构化周/月总结交给 AI 生成工作汇报。")),
                                    ),
                            )
                            .child(
                                std_button(
                                    "todo-settings-open-backup-dir",
                                    i18n::tr_zh_str("打开备份目录"),
                                    BTN_H_STANDARD,
                                )
                                .outline()
                                .flex_shrink_0()
                                .icon(t3k_btn_icon("folder-open"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings_open_todo_backup_dir(cx);
                                })),
                            ),
                    )
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .px(px(10.0))
                            .py(px(7.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .items_center()
                            .gap(px(7.0))
                            .child(
                                lucide_svg("hard-drive", 13.5)
                                    .flex_shrink_0()
                                    .text_color(pal.text_muted),
                            )
                            .child(
                                div()
                                    .id("todo-settings-backup-dir-path")
                                    .flex_1()
                                    .min_w_0()
                                    .truncate()
                                    .font_family(cached_mono_font_family())
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .tooltip(move |w, cx| {
                                        Tooltip::new(backup_dir_tip.clone()).build(w, cx)
                                    })
                                    .child(backup_dir_display),
                            ),
                    )
                    .child(
                        h_dir()
                            .w_full()
                            .flex_wrap()
                            .items_center()
                            .gap(px(8.0))
                            .child(
                                std_button(
                                    "todo-settings-export-md",
                                    i18n::tr_zh_str("导出全库 Markdown"),
                                    BTN_H_STANDARD,
                                )
                                .primary()
                                .flex_shrink_0()
                                .icon(t3k_btn_icon("upload"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings_export_todo_markdown(cx);
                                })),
                            )
                            .child(
                                std_button(
                                    "todo-settings-copy-week",
                                    i18n::tr_zh_str("复制本周总结"),
                                    BTN_H_STANDARD,
                                )
                                .outline()
                                .flex_shrink_0()
                                .icon(t3k_btn_icon("calendar"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings_copy_todo_period_summary(
                                        TodoSummaryPeriod::ThisWeek,
                                        cx,
                                    );
                                })),
                            )
                            .child(
                                std_button(
                                    "todo-settings-copy-month",
                                    i18n::tr_zh_str("复制本月总结"),
                                    BTN_H_STANDARD,
                                )
                                .outline()
                                .flex_shrink_0()
                                .icon(t3k_btn_icon("sparkles"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.settings_copy_todo_period_summary(
                                        TodoSummaryPeriod::ThisMonth,
                                        cx,
                                    );
                                })),
                            ),
                    )
                    .when_some(self.todo_last_export_path.clone(), |col, exported_path| {
                        let path_str = exported_path.display().to_string();
                        let path_tip = SharedString::from(path_str.clone());
                        let path_for_reveal = exported_path.clone();
                        let label_msg = i18n::tr_zh_fmt_str(
                            "最近已导出：{{path}}",
                            &[("path", path_str.as_str())],
                        );
                        col.child(
                            h_dir()
                                .w_full()
                                .min_w_0()
                                .flex_wrap()
                                .px(px(10.0))
                                .py(px(8.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .flex_1()
                                        .min_w_0()
                                        .items_center()
                                        .gap(px(7.0))
                                        .child(
                                            lucide_svg("square-check", 14.0)
                                                .flex_shrink_0()
                                                .text_color(pal.accent_text),
                                        )
                                        .child(
                                            div()
                                                .id("todo-settings-last-export-path")
                                                .flex_1()
                                                .min_w_0()
                                                .truncate()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_primary)
                                                .tooltip(move |w, cx| {
                                                    Tooltip::new(path_tip.clone()).build(w, cx)
                                                })
                                                .child(ltr_isolate(&label_msg)),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .flex_shrink_0()
                                        .items_center()
                                        .gap(px(6.0))
                                        .child(
                                            std_button(
                                                "todo-settings-reveal-export",
                                                i18n::tr_zh_str("定位文件"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .flex_shrink_0()
                                            .icon(t3k_btn_icon("folder-open"))
                                            .on_click(cx.listener(move |this, _, _, cx| {
                                                this.open_todo_backup_path(
                                                    &path_for_reveal,
                                                    true,
                                                    i18n::tr_zh_str("已定位导出的 Markdown 备份文件"),
                                                    cx,
                                                );
                                            })),
                                        )
                                        .child(
                                            std_button(
                                                "todo-settings-copy-export-md",
                                                i18n::tr_zh_str("复制 Markdown"),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .flex_shrink_0()
                                            .icon(t3k_btn_icon("copy"))
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.settings_copy_todo_full_markdown(cx);
                                            })),
                                        ),
                                ),
                        )
                    }),
            )
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .child(i18n::tr_zh_str("从 Microsoft To Do 一键无损导入")),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh_str("支持直接读取本机 Microsoft To Do 客户端数据，或导入 JSON / Outlook CSV / Markdown 文件（自动去重、不重复覆盖）")),
                                    ),
                            )
                            .child(
                                std_button(
                                    "todo-browse-import",
                                    if self.todo_importing {
                                        i18n::tr_zh_str("正在选择文件...")
                                    } else {
                                        i18n::tr_zh_str("选择文件导入")
                                    },
                                    BTN_H_STANDARD,
                                )
                                .outline()
                                .flex_shrink_0()
                                .disabled(self.todo_importing)
                                .icon(t3k_btn_icon("folder-open"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.browse_and_import_todo_file(cx);
                                })),
                            ),
                    )
                    .child(if self.todo_detected_ms_dbs.is_empty() {
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh_str("未在当前系统检测到本地 Microsoft To Do 客户端数据，您仍可通过右上角按钮手动选择导出的 JSON / CSV / Markdown 或本地备份文件完成迁移。"))
                            .into_any_element()
                    } else {
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .child(flat_divider(pal))
                            .child(
                                div()
                                    .py(px(7.0))
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh_fmt_str("已自动探测到 {{count}} 个本机 Microsoft To Do 客户端数据文件", &[("count", &format!("{}", self.todo_detected_ms_dbs.len()))])),
                            )
                            .children(self.todo_detected_ms_dbs.iter().enumerate().map(|(idx, db)| {
                                let size_str = format_bytes_human(db.size_bytes);
                                let db_short_label = fmt_bilingual(
                                    "Microsoft To Do 本机数据库 · {{size}}",
                                    "Microsoft To Do Local DB · {{size}}",
                                    &[("size", size_str.as_str())],
                                );
                                let db_full_path_tip = SharedString::from(format!("{}", db.path.display()));
                                h_dir()
                                    .w_full()
                                    .min_w_0()
                                    .px(px(6.0))
                                    .py(px(8.0))
                                    .rounded(px(R_CONTROL))
                                    .when(idx > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .overflow_hidden()
                                            .gap(px(1.5))
                                            .child(
                                                truncated_text_with_tooltip(
                                                    SharedString::from(format!("todo-ms-acc-{idx}")),
                                                    db.account_hint.clone(),
                                                    12.8,
                                                    FontWeight::MEDIUM,
                                                    pal.text_primary,
                                                )
                                                .w_full(),
                                            )
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!("todo-ms-path-{idx}")))
                                                    .w_full()
                                                    .min_w_0()
                                                    .truncate()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .tabular_nums()
                                                    .text_color(pal.text_muted)
                                                    .tooltip(move |w, cx| {
                                                        Tooltip::new(db_full_path_tip.clone()).build(w, cx)
                                                    })
                                                    .child(db_short_label),
                                            ),
                                    )
                                    .child(
                                        std_button(
                                            SharedString::from(format!("todo-imp-ms-{idx}")),
                                            i18n::tr_zh_str("一键导入"),
                                            BTN_H_COMPACT,
                                        )
                                        .outline()
                                        .flex_shrink_0()
                                        .icon(t3k_btn_icon("download"))
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.import_ms_todo_local_db(idx, cx);
                                        })),
                                    )
                            }))
                            .into_any_element()
                    })
                    .when_some(self.todo_last_import_summary.clone(), |col, msg| {
                        col.child(
                            h_dir()
                                .px(px(10.0))
                                .py(px(8.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_elevated)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .gap(px(7.0))
                                .items_center()
                                .child(lucide_svg("square-check", 14.0).text_color(pal.accent_text))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .child(msg),
                                ),
                        )
                    }),
            )
    }
}
