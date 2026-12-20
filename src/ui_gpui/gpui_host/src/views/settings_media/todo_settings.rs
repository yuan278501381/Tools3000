// ─────────────────────────────────────────────────────────────────────────────
// settings_media/todo_settings.rs — 待办清单本地数据库工作台 (todo)
// ─────────────────────────────────────────────────────────────────────────────

use super::*;
use crate::ui_primitives::{hotkey_empty_prompt, hotkey_recorder_slot, hotkey_recording_prompt};
use tools3000_todo_engine::TodoStore;

impl SettingsAppView {
    fn set_todo_kanban_done_collapsed_default(&mut self, collapsed: bool, cx: &mut Context<Self>) {
        match TodoStore::open(TodoStore::default_data_dir()) {
            Ok(mut store) => match store.set_kanban_done_collapsed_default(collapsed) {
                Ok(()) => {
                    self.todo_kanban_done_collapsed_default = collapsed;
                    push_host_command(HostUiCommand::ReloadTodo);
                    self.toast_text = Some((
                        if collapsed {
                            i18n::tr_zh_str("已开启：看板「已完成」列默认收起为窄条")
                        } else {
                            i18n::tr_zh_str("已关闭：看板「已完成」列默认展开显示")
                        },
                        false,
                    ));
                }
                Err(e) => {
                    self.toast_text = Some((
                        i18n::tr_zh_fmt_str("更新看板偏好失败：{{err}}", &[("err", e.as_str())]),
                        true,
                    ));
                }
            },
            Err(e) => {
                self.toast_text = Some((
                    i18n::tr_zh_fmt_str("更新看板偏好失败：{{err}}", &[("err", e.as_str())]),
                    true,
                ));
            }
        }
        cx.notify();
    }
    fn render_todo_launch_mode_card(
        &self,
        card_id: &'static str,
        icon: &'static str,
        title: SharedString,
        desc: SharedString,
        hotkey_name: &'static str,
        open_label: SharedString,
        open_is_kanban: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let raw_shortcut = self
            .domains
            .get("hotkeys")
            .and_then(|v| v.get(hotkey_name))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let is_rec = self.recording_hotkey.as_deref() == Some(hotkey_name);
        let conflict = self.hotkey_conflicts.get(hotkey_name).cloned();
        let hk_start = hotkey_name.to_string();
        let hk_clear = hotkey_name.to_string();
        let hk_tip = i18n::t_or_str(
            "",
            "点击录制新的全局快捷键 (Esc 取消)",
            "Click to record a new global shortcut (Esc to cancel)",
        );

        elevated_card(pal)
            .id(SharedString::from(format!("todo-mode-card-{card_id}")))
            .flex_1()
            .p(px(14.0))
            .gap(px(10.0))
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_start()
                    .justify_between()
                    .gap(px(10.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .gap(px(9.0))
                            .items_start()
                            .child(
                                div()
                                    .size(px(32.0))
                                    .flex_shrink_0()
                                    .rounded(px(R_CONTROL))
                                    .bg(if open_is_kanban {
                                        hex_alpha(0x7C3AED, if pal.dark { 0x2A } else { 0x14 })
                                    } else {
                                        pal.accent_soft
                                    })
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_svg(icon, 16.0).text_color(if open_is_kanban {
                                        hex_alpha(0x7C3AED, 0xFF)
                                    } else {
                                        pal.accent_text
                                    })),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.5))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_SUBHEAD,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(title),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(desc),
                                    ),
                            ),
                    ),
            )
            .child(flat_divider(pal))
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .gap(px(6.0))
                            .items_center()
                            .flex_wrap()
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh("呼出快捷键")),
                            )
                            .child(
                                div()
                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                        cx.stop_propagation();
                                    })
                                    .child(
                                        hotkey_recorder_slot(
                                            SharedString::from(format!("todo-mode-hk-{card_id}")),
                                            is_rec,
                                            conflict.is_some(),
                                            pal,
                                        )
                                        .tooltip(move |w, cx| {
                                            Tooltip::new(hk_tip.clone()).build(w, cx)
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            if is_rec {
                                                this.cancel_hotkey_recording(cx);
                                            } else {
                                                this.begin_hotkey_recording(hk_start.clone(), cx);
                                            }
                                        }))
                                        .child(if is_rec {
                                            hotkey_recording_prompt(
                                                i18n::t_or(
                                                    "",
                                                    "请按下快捷键... (Esc 取消)",
                                                    "Press shortcut... (Esc to cancel)",
                                                ),
                                                pal,
                                            )
                                            .into_any_element()
                                        } else if raw_shortcut.is_empty() {
                                            hotkey_empty_prompt(
                                                i18n::t_or(
                                                    "",
                                                    "未绑定 · 点击录制",
                                                    "Unbound · Click to record",
                                                ),
                                                pal,
                                            )
                                            .into_any_element()
                                        } else {
                                            kbd_combo(&raw_shortcut, pal).into_any_element()
                                        }),
                                    ),
                            )
                            .when(!raw_shortcut.is_empty() && !is_rec, |row| {
                                row.child(
                                    icon_button(
                                        SharedString::from(format!("todo-mode-hk-clr-{card_id}")),
                                        "x",
                                        i18n::t_or("", "清空此快捷键绑定", "Clear this shortcut"),
                                        BTN_H_COMPACT,
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.apply_hotkey_binding(&hk_clear, "", cx);
                                    })),
                                )
                            }),
                    )
                    .child(
                        std_button(
                            SharedString::from(format!("todo-mode-open-{card_id}")),
                            open_label,
                            BTN_H_COMPACT,
                        )
                        .outline()
                        .flex_shrink_0()
                        .icon(t3k_btn_icon("external-link"))
                        .on_click(move |_, _, _| {
                            if open_is_kanban {
                                push_host_command(HostUiCommand::ShowKanban {
                                    board_id: None,
                                    task_id: None,
                                });
                            } else {
                                push_host_command(HostUiCommand::ShowTodo {
                                    view: None,
                                    task_id: None,
                                });
                            }
                        }),
                    ),
            )
            .when_some(conflict, |col, msg| {
                let conflict_text = fmt_bilingual(
                    "冲突：{{msg}}",
                    "Conflict: {{msg}}",
                    &[("msg", msg.as_str())],
                );
                col.child(
                    h_dir()
                        .gap(px(4.0))
                        .items_center()
                        .child(lucide_svg("circle-alert", 12.5).text_color(pal.danger))
                        .child(
                            div()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.danger)
                                .child(conflict_text),
                        ),
                )
            })
    }

    // ═══════════════════════════════════════════════════════════════════════════
    // 1. 待办清单与看板双工作台 (todo) — 双独立 UI 呼出方式 + 本地数据库 + 快速录入 + 导入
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
                                        .child(i18n::tr_zh_str("Tools3000 原生待办清单与看板")),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh_str("待办清单与看板拆分为两套独立原生 UI，共用同一份本地数据库实时同步，支持分别绑定呼出快捷键")),
                                ),
                        )
                        .child(
                            h_dir()
                                .flex_shrink_0()
                                .flex_wrap()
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
                                        "todo-open-kanban-standalone",
                                        i18n::tr_zh_str("打开看板窗口"),
                                        BTN_H_STANDARD,
                                    )
                                    .outline()
                                    .flex_shrink_0()
                                    .icon(t3k_btn_icon("columns-3"))
                                    .on_click(|_, _, _| {
                                        push_host_command(HostUiCommand::ShowKanban {
                                            board_id: None,
                                            task_id: None,
                                        });
                                    }),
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
            // 双独立 UI 呼出方式配置区（待办清单 vs 看板工作台）
            .child(
                div()
                    .flex()
                    .when(is_narrow, |d| d.flex_col())
                    .when(!is_narrow, |d| d.flex_row_dir())
                    .gap(px(10.0))
                    .child(self.render_todo_launch_mode_card(
                        "todo-list",
                        "square-check",
                        i18n::tr_zh("待办清单 UI"),
                        i18n::tr_zh("专注个人日常执行流：我的一天、重要、已计划、日程提醒、清单分组与置顶微窗"),
                        "Open To Do",
                        i18n::tr_zh("打开待办"),
                        false,
                        pal,
                        cx,
                    ))
                    .child(self.render_todo_launch_mode_card(
                        "kanban-board",
                        "columns-3",
                        i18n::tr_zh("看板工作台 UI"),
                        i18n::tr_zh("专注宽屏多列状态流转：全局看板、独立项目看板、跨列拖拽、列管理与按项目筛选"),
                        "Open Kanban",
                        i18n::tr_zh("打开看板"),
                        true,
                        pal,
                        cx,
                    )),
            )
            // 看板显示偏好（支持配置「已完成」列默认收起为仅显示数量的窄条，点击窄条可随时展开）
            .child(
                elevated_card(pal)
                    .p(px(14.0))
                    .gap(px(10.0))
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(i18n::tr_zh("看板显示偏好")),
                    )
                    .child(flat_divider(pal))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .gap(px(12.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(2.5))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_BODY,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .child(i18n::tr_zh("「已完成」列默认收起为窄条")),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh(
                                                "开启后看板中的「已完成」列默认收起为仅显示数量的窄条，点击窄条可随时展开查看，也可直接拖入任务完成",
                                            )),
                                    ),
                            )
                            .child(
                                Switch::new("todo-kanban-done-collapsed-sw")
                                    .checked(self.todo_kanban_done_collapsed_default)
                                    .on_change(cx.listener(|this, checked, _, cx| {
                                        this.set_todo_kanban_done_collapsed_default(*checked, cx);
                                    })),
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
                                    .child(Styled::h(
                                        Input::new(
                                            self.lazy_input(super::LazyInputSlot::TodoQuickAdd),
                                        )
                                        .cleanable(true),
                                        crate::typography::spx(BTN_H_STANDARD),
                                    )),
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
                                let db_path_label = format!(
                                    "{} · {}",
                                    format_bytes_human(db.size_bytes),
                                    db.path.display()
                                );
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
                                                truncated_text_with_tooltip(
                                                    SharedString::from(format!("todo-ms-path-{idx}")),
                                                    db_path_label,
                                                    11.8,
                                                    FontWeight::MEDIUM,
                                                    pal.text_muted,
                                                )
                                                .w_full(),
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
