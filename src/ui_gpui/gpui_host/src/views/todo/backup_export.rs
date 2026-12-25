// ─────────────────────────────────────────────────────────────────────────────
// todo/backup_export.rs — 待办 Markdown 备份一键直达与 AI 周/月总结交付模块
//
// 职责：
//   1. 统一安全打开目录 / 高亮定位文件通道（联机统一走 C++ `system.openFolder`，
//      支持用户自定义文件管理器与前台焦点移交；离线独立模式回退 explorer.exe）；
//   2. 全库 Markdown 落盘导出（自动创建目录，100% 遵循 TodoStore::default_data_dir() SSOT）；
//   3. 顶栏「备份」下拉入口与紧凑备份/AI 总结浮层菜单；
//   4. 导出后状态条一键直达胶囊（「打开所在文件夹」定位选中 + 「复制 Markdown」）。
// ─────────────────────────────────────────────────────────────────────────────

use std::path::{Path, PathBuf};

use chrono::Local;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::v_flex;
use gpui_kit::{
    div, px, ClipboardItem, Context, FontWeight, InteractiveElement as _, IntoElement,
    ParentElement as _, SharedString, StatefulInteractiveElement as _, Styled as _,
};
use serde_json::{json, Value};
use tools3000_ipc_client::call_rpc;
use tools3000_todo_engine::{
    export_period_summary_markdown, export_to_markdown, today_iso_date, TodoDatabase, TodoStore,
    TodoSummaryPeriod,
};

use crate::assets_icons::lucide_svg;
use crate::host_router::is_ipc_connected;
use crate::i18n::{self, h_dir, ltr_isolate, RtlStyledExt};
use crate::theme_bridge::{cached_mono_font_family, hex_alpha, GpuiPalette};
use crate::ui_primitives::{
    flat_divider, fpx, spx, titlebar_clickable, BTN_H_COMPACT, R_CONTROL, TYPE_BODY, TYPE_CAPTION,
};

use super::{ActivePopover, AsyncTodoOutcome, TodoAppView};

/// 获取待办备份目录单一事实源路径（标准版/便携版均自动对齐 TodoStore 数据目录）
pub(crate) fn todo_backup_dir() -> PathBuf {
    TodoStore::default_data_dir()
}

/// 确保待办备份目录真实存在后返回其路径
pub(crate) fn ensure_todo_backup_dir() -> Result<PathBuf, String> {
    let dir = todo_backup_dir();
    std::fs::create_dir_all(&dir).map_err(|e| e.to_string())?;
    Ok(dir)
}

/// 将全库待办导出为 `todo_export_<YYYY-MM-DD>.md` 写入指定目录（自动建目录）
pub(crate) fn export_todo_database_markdown_to_dir(
    db: &TodoDatabase,
    dir: &Path,
    today_iso: &str,
) -> Result<PathBuf, String> {
    std::fs::create_dir_all(dir).map_err(|e| e.to_string())?;
    let path = dir.join(format!("todo_export_{today_iso}.md"));
    let md = export_to_markdown(db);
    std::fs::write(&path, md).map_err(|e| e.to_string())?;
    Ok(path)
}

/// 将全库待办导出到默认待办备份目录并返回完整文件路径
pub(crate) fn export_todo_database_markdown_file(db: &TodoDatabase) -> Result<PathBuf, String> {
    let dir = todo_backup_dir();
    export_todo_database_markdown_to_dir(db, &dir, &today_iso_date())
}

/// 生成本周或本月的 AI 友好待办总结 Markdown（自动取当前本地日期）
pub(crate) fn build_current_period_summary_markdown(
    db: &TodoDatabase,
    period: TodoSummaryPeriod,
) -> String {
    export_period_summary_markdown(db, period, Local::now().date_naive())
}

/// 离线未连接 C++ 主进程时的安全文件管理器兜底启动
pub(crate) fn spawn_explorer_fallback(target_path: &Path, reveal_file: bool) -> Result<(), String> {
    if !reveal_file {
        std::fs::create_dir_all(target_path).map_err(|e| e.to_string())?;
    }
    let mut cmd = std::process::Command::new("explorer.exe");
    if reveal_file {
        cmd.arg(format!("/select,{}", target_path.display()));
    } else {
        cmd.arg(target_path);
    }
    cmd.spawn().map(|_| ()).map_err(|e| e.to_string())
}

/// 统一通过 C++ `system.openFolder`（自动支持自定义文件管理器 + 前景移交）打开目录或定位文件；
/// 离线独立模式下回退本地 explorer.exe，避免静态门禁违规。
pub(crate) fn open_or_reveal_path_with_host(
    rpc_target: &str,
    target_path: &Path,
    reveal_file: bool,
    on_host_result: impl FnOnce(bool) + Send + 'static,
) -> Result<bool, String> {
    if !reveal_file {
        std::fs::create_dir_all(target_path).map_err(|e| e.to_string())?;
    } else if !target_path.exists() {
        return Err(i18n::tr_zh_str("导出的 Markdown 文件已不存在"));
    }

    if is_ipc_connected() {
        let path_str = target_path.display().to_string();
        call_rpc(
            rpc_target,
            "system.openFolder",
            json!({ "path": path_str }),
            move |val| {
                let ok = val
                    .get("success")
                    .and_then(Value::as_bool)
                    .unwrap_or(false);
                on_host_result(ok);
            },
        );
        Ok(true)
    } else {
        spawn_explorer_fallback(target_path, reveal_file)?;
        Ok(false)
    }
}

impl TodoAppView {
    /// 写入文本到系统剪贴板（GPUI 原生剪贴板 + 联机宿主双重保障）
    fn write_markdown_to_clipboard(&self, md: String, cx: &mut Context<Self>) {
        cx.write_to_clipboard(ClipboardItem::new_string(md.clone()));
        if is_ipc_connected() {
            call_rpc("todo", "todo.copyText", json!({ "text": md }), |_| {});
        }
    }

    /// 导出全库 Markdown 并立即定位选中刚导出的文件
    pub(super) fn export_full_markdown_and_reveal(&mut self, cx: &mut Context<Self>) {
        self.active_popover = ActivePopover::None;
        match export_todo_database_markdown_file(self.store.database()) {
            Ok(path) => {
                let p = path.display().to_string();
                self.last_exported_md_path = Some(path.clone());
                self.status_notice = Some(i18n::tr_zh_fmt_str(
                    "已导出全库至 {{path}}",
                    &[("path", p.as_str())],
                ));
                let queue = self.async_outcomes.clone();
                match open_or_reveal_path_with_host("todo", &path, true, move |ok| {
                    if !ok {
                        Self::push_async_outcome(
                            &queue,
                            AsyncTodoOutcome::ToastError(i18n::tr_zh_str("打开待办备份目录失败")),
                        );
                    }
                }) {
                    Ok(true) => self.spawn_async_outcome_poller(cx, 80),
                    Ok(false) => {}
                    Err(err) => {
                        self.status_notice = Some(err);
                    }
                }
            }
            Err(err) => {
                self.status_notice = Some(i18n::tr_zh_fmt_str(
                    "导出 Markdown 失败：{{err}}",
                    &[("err", err.as_str())],
                ));
            }
        }
        cx.notify();
    }

    /// 一键打开待办备份目录
    pub(super) fn open_backup_directory(&mut self, cx: &mut Context<Self>) {
        self.active_popover = ActivePopover::None;
        match ensure_todo_backup_dir() {
            Ok(dir) => {
                let queue = self.async_outcomes.clone();
                match open_or_reveal_path_with_host("todo", &dir, false, move |ok| {
                    if ok {
                        Self::push_async_outcome(
                            &queue,
                            AsyncTodoOutcome::ToastNotice(i18n::tr_zh_str("已打开待办备份目录")),
                        );
                    } else {
                        Self::push_async_outcome(
                            &queue,
                            AsyncTodoOutcome::ToastError(i18n::tr_zh_str("打开待办备份目录失败")),
                        );
                    }
                }) {
                    Ok(true) => {
                        self.status_notice = Some(i18n::tr_zh_str("已打开待办备份目录"));
                        self.spawn_async_outcome_poller(cx, 80);
                    }
                    Ok(false) => {
                        self.status_notice = Some(i18n::tr_zh_str("已打开待办备份目录"));
                    }
                    Err(err) => {
                        self.status_notice = Some(i18n::tr_zh_fmt_str(
                            "导出 Markdown 失败：{{err}}",
                            &[("err", err.as_str())],
                        ));
                    }
                }
            }
            Err(err) => {
                self.status_notice = Some(i18n::tr_zh_fmt_str(
                    "导出 Markdown 失败：{{err}}",
                    &[("err", err.as_str())],
                ));
            }
        }
        cx.notify();
    }

    /// 高亮定位最近一次导出的 Markdown 文件
    pub(super) fn reveal_last_exported_markdown(&mut self, cx: &mut Context<Self>) {
        let Some(path) = self.last_exported_md_path.clone() else {
            self.open_backup_directory(cx);
            return;
        };
        if !path.exists() {
            self.status_notice = Some(i18n::tr_zh_str("导出的 Markdown 文件已不存在"));
            cx.notify();
            return;
        }
        let queue = self.async_outcomes.clone();
        match open_or_reveal_path_with_host("todo", &path, true, move |ok| {
            if ok {
                Self::push_async_outcome(
                    &queue,
                    AsyncTodoOutcome::ToastNotice(i18n::tr_zh_str("已定位导出的 Markdown 备份文件")),
                );
            } else {
                Self::push_async_outcome(
                    &queue,
                    AsyncTodoOutcome::ToastError(i18n::tr_zh_str("打开待办备份目录失败")),
                );
            }
        }) {
            Ok(true) => {
                self.status_notice = Some(i18n::tr_zh_str("已定位导出的 Markdown 备份文件"));
                self.spawn_async_outcome_poller(cx, 80);
            }
            Ok(false) => {
                self.status_notice = Some(i18n::tr_zh_str("已定位导出的 Markdown 备份文件"));
            }
            Err(err) => {
                self.status_notice = Some(err);
            }
        }
        cx.notify();
    }

    /// 复制周期总结（本周 / 本月）Markdown 到系统剪贴板
    pub(super) fn copy_period_summary_markdown(
        &mut self,
        period: TodoSummaryPeriod,
        cx: &mut Context<Self>,
    ) {
        self.active_popover = ActivePopover::None;
        let md = build_current_period_summary_markdown(self.store.database(), period);
        self.write_markdown_to_clipboard(md, cx);
        self.status_notice = Some(match period {
            TodoSummaryPeriod::ThisWeek => {
                i18n::tr_zh_str("已复制本周待办总结 (Markdown)，可直接粘贴给 AI 生成周报")
            }
            TodoSummaryPeriod::ThisMonth => {
                i18n::tr_zh_str("已复制本月待办总结 (Markdown)，可直接粘贴给 AI 生成月报")
            }
        });
        cx.notify();
    }

    /// 复制全库待办 Markdown 到系统剪贴板
    pub(super) fn copy_full_markdown_to_clipboard(&mut self, cx: &mut Context<Self>) {
        self.active_popover = ActivePopover::None;
        let md = export_to_markdown(self.store.database());
        self.write_markdown_to_clipboard(md, cx);
        self.status_notice = Some(i18n::tr_zh_str("已复制全库待办 Markdown 到剪贴板"));
        cx.notify();
    }

    /// 顶栏宽窗「备份」下拉按钮
    pub(super) fn render_topbar_backup_button(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let menu_open = matches!(self.active_popover, ActivePopover::BackupMenu);
        titlebar_clickable(
            h_dir()
                .id("todo-top-export-md")
                .h(spx(BTN_H_COMPACT))
                .px(spx(9.0))
                .rounded(px(R_CONTROL))
                .gap(px(5.0))
                .items_center()
                .cursor_pointer()
                .bg(if menu_open {
                    pal.control_active
                } else {
                    gpui_kit::transparent_black()
                })
                .border_1()
                .border_color(if menu_open {
                    pal.border_strong
                } else {
                    gpui_kit::transparent_black()
                })
                .hover(|s| s.bg(pal.wash_strong)),
        )
        .tooltip(|w, cx| Tooltip::new(i18n::tr_zh("备份与 AI 总结")).build(w, cx))
        .on_click(cx.listener(|this, _, _, cx| {
            this.toggle_popover(ActivePopover::BackupMenu, cx);
        }))
        .child(
            lucide_svg("upload", 13.5)
                .flex_shrink_0()
                .text_color(if menu_open {
                    pal.accent_text
                } else {
                    pal.text_secondary
                }),
        )
        .child(
            div()
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(FontWeight::MEDIUM)
                .text_color(pal.text_primary)
                .whitespace_nowrap()
                .child(i18n::tr_zh("备份")),
        )
        .child(
            lucide_svg("chevron-down", 11.5)
                .flex_shrink_0()
                .text_color(pal.text_muted),
        )
    }

    /// 顶栏窄窗 / 置顶微窗紧凑「备份」图标按钮
    pub(super) fn render_topbar_backup_button_compact(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let menu_open = matches!(self.active_popover, ActivePopover::BackupMenu);
        titlebar_clickable(
            div()
                .id("todo-top-backup-compact")
                .size(px(BTN_H_COMPACT))
                .rounded(px(R_CONTROL))
                .flex()
                .items_center()
                .justify_center()
                .cursor_pointer()
                .bg(if menu_open {
                    pal.control_active
                } else {
                    gpui_kit::transparent_black()
                })
                .border_1()
                .border_color(if menu_open {
                    pal.border_strong
                } else {
                    gpui_kit::transparent_black()
                })
                .hover(|s| s.bg(pal.wash_strong)),
        )
        .tooltip(|w, cx| Tooltip::new(i18n::tr_zh("备份与 AI 总结")).build(w, cx))
        .on_click(cx.listener(|this, _, _, cx| {
            this.toggle_popover(ActivePopover::BackupMenu, cx);
        }))
        .child(
            lucide_svg("upload", 13.5).text_color(if menu_open {
                pal.accent_text
            } else {
                pal.text_secondary
            }),
        )
    }

    /// 顶栏「备份」下拉菜单本体（外层由 `popovers.rs` 的 `wrap_card!` 承接滚动，严禁同链 absolute+scrollbar）
    pub(super) fn render_backup_menu(
        &self,
        shell: gpui_kit::Div,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let backup_dir_str = todo_backup_dir().display().to_string();
        let backup_dir_tip = SharedString::from(backup_dir_str.clone());
        let backup_dir_display = ltr_isolate(&backup_dir_str);

        let menu_row = |id: &'static str, icon: &'static str, label: SharedString, accent: bool| {
            h_dir()
                .id(id)
                .w_full()
                .min_h(spx(34.0))
                .px(px(12.0))
                .py(px(6.0))
                .gap(px(9.0))
                .items_center()
                .cursor_pointer()
                .hover(move |s| s.bg(pal.wash_strong))
                .child(
                    lucide_svg(icon, 14.5).flex_shrink_0().text_color(if accent {
                        pal.accent_text
                    } else {
                        pal.text_secondary
                    }),
                )
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(fpx(TYPE_BODY))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_primary)
                        .text_start_dir()
                        .overflow_x_hidden()
                        .text_ellipsis()
                        .whitespace_nowrap()
                        .child(label),
                )
        };

        let section_hdr = |title: SharedString| {
            div()
                .w_full()
                .px(px(12.0))
                .pt(px(8.0))
                .pb(px(4.0))
                .text_size(fpx(TYPE_CAPTION))
                .font_weight(FontWeight::SEMIBOLD)
                .text_color(pal.text_muted)
                .text_start_dir()
                .child(title)
        };

        shell.child(
            v_flex()
                .w_full()
                .pb(px(8.0))
                // 顶部标题与备份路径速览
                .child(
                    v_flex()
                        .w_full()
                        .px(px(12.0))
                        .pt(px(10.0))
                        .pb(px(8.0))
                        .gap(px(4.0))
                        .child(
                            h_dir()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .items_center()
                                        .gap(px(7.0))
                                        .child(
                                            lucide_svg("upload", 14.0)
                                                .flex_shrink_0()
                                                .text_color(pal.accent_text),
                                        )
                                        .child(
                                            div()
                                                .text_size(fpx(TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .child(i18n::tr_zh("备份与 AI 总结")),
                                        ),
                                )
                                .child(
                                    div()
                                        .id("todo-backup-menu-close")
                                        .size(px(22.0))
                                        .rounded(px(6.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.active_popover = ActivePopover::None;
                                            cx.notify();
                                        }))
                                        .child(lucide_svg("x", 13.0).text_color(pal.text_muted)),
                                ),
                        )
                        .child(
                            div()
                                .id("todo-backup-dir-preview")
                                .w_full()
                                .min_w_0()
                                .truncate()
                                .font_family(cached_mono_font_family())
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_muted)
                                .tooltip(move |w, cx| {
                                    Tooltip::new(backup_dir_tip.clone()).build(w, cx)
                                })
                                .child(backup_dir_display),
                        ),
                )
                .child(flat_divider(pal))
                // 分组 1：本地 Markdown 备份与目录直达
                .child(section_hdr(i18n::tr_zh("本地 Markdown 备份")))
                .child(
                    menu_row(
                        "todo-backup-export-reveal",
                        "file-text",
                        i18n::tr_zh("导出全库 Markdown 并定位文件"),
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.export_full_markdown_and_reveal(cx);
                    })),
                )
                .child(
                    menu_row(
                        "todo-backup-open-dir",
                        "folder-open",
                        i18n::tr_zh("一键打开备份目录"),
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.open_backup_directory(cx);
                    })),
                )
                .child(div().my(px(4.0)).child(flat_divider(pal)))
                // 分组 2：AI 周报 / 月报一键复制
                .child(section_hdr(i18n::tr_zh("AI 周报 / 月报总结")))
                .child(
                    menu_row(
                        "todo-backup-copy-week",
                        "calendar",
                        i18n::tr_zh("复制本周总结 (Markdown)"),
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.copy_period_summary_markdown(TodoSummaryPeriod::ThisWeek, cx);
                    })),
                )
                .child(
                    menu_row(
                        "todo-backup-copy-month",
                        "sparkles",
                        i18n::tr_zh("复制本月总结 (Markdown)"),
                        true,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.copy_period_summary_markdown(TodoSummaryPeriod::ThisMonth, cx);
                    })),
                )
                .child(
                    menu_row(
                        "todo-backup-copy-all",
                        "copy",
                        i18n::tr_zh("复制全库 Markdown"),
                        false,
                    )
                    .on_click(cx.listener(|this, _, _, cx| {
                        this.copy_full_markdown_to_clipboard(cx);
                    })),
                )
                // 底部 AI 场景提示条
                .child(
                    div()
                        .mx(px(10.0))
                        .mt(px(6.0))
                        .px(px(9.0))
                        .py(px(6.0))
                        .rounded(px(R_CONTROL))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(pal.border_hairline)
                        .text_size(fpx(TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .text_start_dir()
                        .child(i18n::tr_zh(
                            "复制后可直接粘贴给 DeepSeek / 豆包 / ChatGPT 生成周报或月报",
                        )),
                ),
        )
    }

    /// 导出成功后的状态条一键直达胶囊（「打开所在文件夹」定位文件 + 「复制 Markdown」+ 收起）
    pub(super) fn render_status_export_actions(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        self.last_exported_md_path.as_ref()?;
        let pill_bg = hex_alpha(0x2563EB, if pal.dark { 0x26 } else { 0x14 });
        let pill_border = hex_alpha(0x2563EB, if pal.dark { 0x52 } else { 0x36 });
        let pill_hover = hex_alpha(0x2563EB, if pal.dark { 0x3A } else { 0x22 });

        Some(
            h_dir()
                .flex_shrink_0()
                .items_center()
                .gap(px(5.0))
                .child(
                    h_dir()
                        .id("todo-status-reveal-export")
                        .h(spx(21.0))
                        .px(px(8.0))
                        .gap(px(4.0))
                        .items_center()
                        .rounded(px(99.0))
                        .cursor_pointer()
                        .bg(pill_bg)
                        .border_1()
                        .border_color(pill_border)
                        .hover(move |s| s.bg(pill_hover))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.reveal_last_exported_markdown(cx);
                        }))
                        .child(
                            lucide_svg("folder-open", 11.5)
                                .flex_shrink_0()
                                .text_color(pal.accent_text),
                        )
                        .child(
                            div()
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.accent_text)
                                .whitespace_nowrap()
                                .child(i18n::tr_zh("打开所在文件夹")),
                        ),
                )
                .child(
                    h_dir()
                        .id("todo-status-copy-export")
                        .h(spx(21.0))
                        .px(px(8.0))
                        .gap(px(4.0))
                        .items_center()
                        .rounded(px(99.0))
                        .cursor_pointer()
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(pal.border_subtle)
                        .hover(move |s| s.bg(pal.wash_strong))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.copy_full_markdown_to_clipboard(cx);
                        }))
                        .child(
                            lucide_svg("copy", 11.5)
                                .flex_shrink_0()
                                .text_color(pal.text_secondary),
                        )
                        .child(
                            div()
                                .text_size(fpx(TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_primary)
                                .whitespace_nowrap()
                                .child(i18n::tr_zh("复制 Markdown")),
                        ),
                )
                .child(
                    div()
                        .id("todo-status-dismiss-export")
                        .size(px(19.0))
                        .rounded(px(99.0))
                        .flex()
                        .items_center()
                        .justify_center()
                        .cursor_pointer()
                        .tooltip(|w, cx| Tooltip::new(i18n::tr_zh("关闭提示")).build(w, cx))
                        .hover(|s| s.bg(pal.wash_strong))
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.last_exported_md_path = None;
                            cx.notify();
                        }))
                        .child(lucide_svg("x", 11.0).text_color(pal.text_muted)),
                )
                .into_any_element(),
        )
    }

    /// 置顶微窗模式（底栏隐藏）下，若刚刚导出了 Markdown，在主画布顶栏下方呈现紧凑直达条
    pub(super) fn render_compact_export_notice_bar(
        &self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        if !self.compact_topmost {
            return None;
        }
        let path = self.last_exported_md_path.as_ref()?;
        let actions = self.render_status_export_actions(pal, cx)?;
        let fname = path
            .file_name()
            .map(|n| n.to_string_lossy().to_string())
            .unwrap_or_else(|| path.display().to_string());
        Some(
            h_dir()
                .w_full()
                .flex_shrink_0()
                .flex_wrap()
                .px(px(12.0))
                .py(px(6.0))
                .gap(px(6.0))
                .items_center()
                .justify_between()
                .bg(pal.surface_elevated)
                .border_b_1()
                .border_color(pal.border_hairline)
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .truncate()
                        .font_family(cached_mono_font_family())
                        .text_size(fpx(TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_secondary)
                        .child(ltr_isolate(&fname)),
                )
                .child(actions)
                .into_any_element(),
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use std::sync::atomic::{AtomicU64, Ordering};
    use tools3000_todo_engine::{import_from_markdown_str, QuickAddParams};

    static TEST_SEQ: AtomicU64 = AtomicU64::new(1);

    fn temp_export_dir(tag: &str) -> PathBuf {
        let seq = TEST_SEQ.fetch_add(1, Ordering::Relaxed);
        let dir = std::env::temp_dir().join(format!(
            "tools3000_todo_backup_export_{tag}_{}_{}",
            std::process::id(),
            seq
        ));
        let _ = std::fs::remove_dir_all(&dir);
        dir
    }

    #[test]
    fn export_todo_database_markdown_to_dir_creates_missing_dir_and_roundtrips() {
        let base = temp_export_dir("auto_mkdir");
        let store_dir = base.join("store");
        let export_dir = base.join("nested_missing_backup_dir");
        assert!(!export_dir.exists());

        let mut store = TodoStore::open(&store_dir).expect("open store");
        let list = store
            .create_list("周报清单", "blue", "list")
            .expect("create list");
        store
            .add_task(QuickAddParams {
                title: "验证备份目录直达".into(),
                list_id: list.id,
                important: true,
                due_date: "2026-12-25".into(),
                ..Default::default()
            })
            .expect("add task");

        let out_path = export_todo_database_markdown_to_dir(
            store.database(),
            &export_dir,
            "2026-12-25",
        )
        .expect("export markdown");
        assert_eq!(out_path, export_dir.join("todo_export_2026-12-25.md"));
        assert!(out_path.is_file());

        let content = std::fs::read_to_string(&out_path).expect("read exported md");
        assert!(content.contains("## 周报清单"));
        assert!(content.contains("验证备份目录直达"));

        // 无损导入验证
        let mut store2 = TodoStore::open(base.join("store2")).expect("open store2");
        let summary = import_from_markdown_str(&mut store2, &content).expect("import back");
        assert_eq!(summary.tasks_imported, 1);

        let _ = std::fs::remove_dir_all(&base);
    }
}
