// ─────────────────────────────────────────────────────────────────────────────
// settings_media/todo_settings.rs — 待办清单本地数据库工作台 (todo)
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

impl SettingsAppView {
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
