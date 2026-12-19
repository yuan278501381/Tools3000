// ─────────────────────────────────────────────────────────────────────────────
// todo/mod.rs — Tools3000 To Do 模块化原生任务工作台
//
// 核心能力全景：
//   - 任务详情：提醒我（含后台零轮询精准弹窗与推迟）、迷你月历截止日期（逾期高亮）、
//     增强重复周期（每天/工作日/每周/每月/每年/自定义间隔与星期）、本地跟进人/责任人（历史联想 + 委派跟进视图）、
//     本地附件（路径引用 + 剪贴板截图托管副本 + 拖拽挂载 + 缩略预览/打开/定位/移除）；
//   - 窗口专注：「保持在顶部 (Alt+向上)」画中画单栏微窗 + 退出无损复原原几何；
//   - 列表管理：重命名列表、6 维排序与升降序记忆、三层独立清单主题（7 纯色 / 7 淡彩纸 / 8 零体积 GPU 艺术画布 / 自定义本地壁纸）、
//     打印此列表（@media print HTML）、邮件发送、一键复制日报纯文本、开始菜单/桌面深链快捷方式、安全二次确认删除；
//   - 完整保留 TodoStore WAL 持久化、Markdown 导出及 Microsoft To Do 四格式双通道无损导入。
// ─────────────────────────────────────────────────────────────────────────────

pub mod detail_pane;
pub mod kanban;
pub mod popovers;
pub mod quick_add;
pub mod reminder_popup;
pub mod theme;

use std::path::{Path, PathBuf};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use chrono::{Datelike, Local, NaiveDate, Weekday};
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::spinner::Spinner;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{v_flex, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, rgba, AppContext as _, ClipboardItem, Context, Entity, ExternalPaths, FocusHandle,
    Focusable, FontWeight, HighlightStyle, InteractiveElement as _, IntoElement, MouseButton,
    MouseDownEvent, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, StyledText, Subscription, UnderlineStyle, Window,
};
use serde_json::{json, Value};
use tools3000_ipc_client::call_rpc;
use tools3000_todo_engine::import_export::{
    detect_microsoft_todo_local_dbs, import_from_file, import_from_microsoft_todo_sqlite,
    DetectedMicrosoftTodoDb, ImportSummary,
};
use tools3000_todo_engine::{
    export_list_to_plain_text, export_list_to_printable_html, export_to_markdown,
    normalize_line_breaks, now_unix_ms, today_iso_date, DueUrgency, QuickAddParams,
    RecurrenceRule, TodoList, TodoSortBy, TodoStore, TodoTask, KANBAN_VIEW_MODE_KANBAN, LIST_ALL,
    LIST_ASSIGNED, LIST_COMPLETED, LIST_GLOBAL_BOARD, LIST_IMPORTANT, LIST_MY_DAY, LIST_PLANNED,
    LIST_TASKS,
};

use self::detail_pane::{
    default_next_reminder_dt, describe_due_date_i18n, format_recurrence_summary_i18n,
    format_reminder_display_i18n, parse_custom_date_ymd, parse_custom_time_hhmm,
    resolve_todo_escape_action, TodoEscapeAction,
};

use crate::assets_icons::lucide_svg;
use crate::host_router::is_ipc_connected;
use crate::i18n::{self, h_dir, icon_chevron_forward, is_rtl, ltr_isolate, RtlStyledExt};
use crate::ipc_errors::friendly_backend_error;
use crate::theme_bridge::{apply_gpui_theme, hex_alpha, GpuiPalette};
use crate::ui_primitives::{
    animated_page_enter, desktop_status_bar, elevated_card, flat_divider, floating_shadows,
    kbd_cap_compact, kbd_combo_compact, mono_nav_icon, pill_shadows, t3k_btn_icon,
    titlebar_clickable, tools3000_brand_logo, truncated_text_with_tooltip, BTN_H_COMPACT,
    BTN_H_STANDARD, R_CARD, R_CONTROL,
};
use crate::window_shell::{
    enter_compact_topmost_window, exit_compact_topmost_window,
    is_own_window_visible_and_unminimized, SavedWindowRect,
};

use self::theme::{render_list_theme_backdrop, ResolvedListTheme};

pub const TODO_WINDOW_TITLE: &str = "Tools3000 To Do";
const COMPACT_WIDTH_DIP: f32 = 368.0;
const COMPACT_HEIGHT_DIP: f32 = 596.0;
const COMPLETED_PAGE_STEP: usize = 60;
const MAX_INLINE_TITLE_LINES: usize = 8;
const CANVAS_CORNER_RADIUS: f32 = 8.0;
const TASK_CARD_RADIUS: f32 = 5.0;
const NARROW_DRAWER_BREAKPOINT_DIP: f32 = 720.0;
const SIDEBAR_WIDTH_DIP: f32 = 236.0;
const SIDEBAR_DRAWER_WIDTH_DIP: f32 = 252.0;
const DETAIL_PANE_WIDTH_DIP: f32 = 336.0;
const EXTERNAL_SYNC_POLL_INTERVAL_MS: u64 = 1200;

/// 响应式导航抽屉判定（置顶微窗或窗口被拖窄至断点以下时自动收纳为左上角汉堡抽屉）
fn should_use_drawer_nav(compact_topmost: bool, viewport_width_dip: f32) -> bool {
    compact_topmost || (viewport_width_dip > 1.0 && viewport_width_dip < NARROW_DRAWER_BREAKPOINT_DIP)
}

/// 计算主任务画布四角独立圆角半径 (tl, tr, bl, br) — 彻底消除「上圆下尖」割裂感
fn resolve_canvas_corner_radii(
    use_drawer_nav: bool,
    show_detail_docked: bool,
) -> (f32, f32, f32, f32) {
    if use_drawer_nav {
        (0.0, 0.0, 0.0, 0.0)
    } else if show_detail_docked {
        (
            CANVAS_CORNER_RADIUS,
            CANVAS_CORNER_RADIUS,
            CANVAS_CORNER_RADIUS,
            CANVAS_CORNER_RADIUS,
        )
    } else {
        (CANVAS_CORNER_RADIUS, 0.0, CANVAS_CORNER_RADIUS, 0.0)
    }
}

/// 按当前 LTR/RTL 方向对称镜像主任务画布四角圆角（RTL 下侧栏翻至右侧，画布靠右侧栏圆角对称镜像）
fn resolve_canvas_corner_radii_for_dir(
    use_drawer_nav: bool,
    show_detail_docked: bool,
    rtl: bool,
) -> (f32, f32, f32, f32) {
    let (tl, tr, bl, br) = resolve_canvas_corner_radii(use_drawer_nav, show_detail_docked);
    if rtl {
        (tr, tl, br, bl)
    } else {
        (tl, tr, bl, br)
    }
}

/// 多语言星期简写（周一..周日）
pub(super) fn localized_weekday_short(w: Weekday) -> SharedString {
    match w {
        Weekday::Mon => i18n::tr_zh("周一"),
        Weekday::Tue => i18n::tr_zh("周二"),
        Weekday::Wed => i18n::tr_zh("周三"),
        Weekday::Thu => i18n::tr_zh("周四"),
        Weekday::Fri => i18n::tr_zh("周五"),
        Weekday::Sat => i18n::tr_zh("周六"),
        Weekday::Sun => i18n::tr_zh("周日"),
    }
}

/// 多语言单字/极简星期表头（1=一 .. 7=日）
pub(super) fn localized_weekday_single(day_num: u8) -> SharedString {
    match day_num {
        1 => i18n::tr_zh("一"),
        2 => i18n::tr_zh("二"),
        3 => i18n::tr_zh("三"),
        4 => i18n::tr_zh("四"),
        5 => i18n::tr_zh("五"),
        6 => i18n::tr_zh("六"),
        _ => i18n::tr_zh("日"),
    }
}

/// 多语言排序依据标签
pub(super) fn localized_sort_label(sort: TodoSortBy) -> SharedString {
    match sort {
        TodoSortBy::Default => i18n::tr_zh("默认顺序"),
        TodoSortBy::Importance => i18n::tr_zh("重要性"),
        TodoSortBy::DueDate => i18n::tr_zh("截止日期"),
        TodoSortBy::MyDay => i18n::tr_zh("已添加到「我的一天」"),
        TodoSortBy::Alphabetical => i18n::tr_zh("按字母顺序"),
        TodoSortBy::CreatedAt => i18n::tr_zh("创建日期"),
    }
}

/// 侧栏清单拖放载荷（支持拖入分组或拖回顶层未分组区域）
#[derive(Debug, Clone)]
pub(super) struct DraggedListPayload {
    pub list_id: String,
    pub list_name: String,
}

/// 侧栏拖拽清单时跟随鼠标的精致悬浮微卡
struct DraggedListPreview {
    label: String,
    dark: bool,
}

impl Render for DraggedListPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let pal = GpuiPalette::from_tokens(self.dark, "blue");
        h_dir()
            .px(px(10.0))
            .py(px(6.0))
            .gap(px(7.0))
            .items_center()
            .rounded(px(8.0))
            .bg(if self.dark {
                gpui_kit::rgb(0x232836)
            } else {
                gpui_kit::rgb(0xFFFFFF)
            })
            .border_1()
            .border_color(pal.accent)
            .shadow(floating_shadows(self.dark))
            .child(lucide_svg("list", 13.5).flex_shrink_0().text_color(pal.accent_text))
            .child(
                div()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_primary)
                    .child(self.label.clone()),
            )
    }
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum ActivePopover {
    None,
    Reminder,
    DueDate { year: i32, month: u32 },
    Recurrence,
    Assignee,
    MoveToList,
    ListMoreMenu,
    KanbanColumnMenu {
        board_id: String,
        status_id: String,
        anchor: (f32, f32),
        confirm_delete: bool,
    },
    SidebarListMenu {
        list_id: String,
        list_name: String,
        anchor: (f32, f32),
    },
    SidebarGroupMenu {
        group_id: String,
        group_name: String,
        anchor: (f32, f32),
    },
    TaskContextMenu {
        task_id: String,
        anchor: (f32, f32),
        move_sub_open: bool,
    },
}

pub(super) enum AsyncTodoOutcome {
    ImportFileSelected(String),
    ImportFileCanceled,
    ImportFileFailed(String),
    AttachmentsPicked(String, Vec<String>),
    ClipboardAttachmentSaved(String, String, Vec<String>),
    ThemeImagePicked(String, String),
    ToastNotice(String),
    ToastError(String),
}

pub(super) fn format_file_size(bytes: u64) -> String {
    const KB: f64 = 1024.0;
    const MB: f64 = 1024.0 * 1024.0;
    let b = bytes as f64;
    if b >= MB {
        format!("{:.1} MB", b / MB)
    } else if b >= KB {
        format!("{:.0} KB", b / KB)
    } else {
        format!("{bytes} B")
    }
}

fn format_import_notice(prefix: &str, summary: &ImportSummary) -> String {
    let lists_cnt = summary.lists_imported.to_string();
    let tasks_cnt = summary.tasks_imported.to_string();
    let mut parts = vec![
        i18n::tr_zh_fmt_str("新增清单 {{count}}", &[("count", &lists_cnt)]),
        i18n::tr_zh_fmt_str("新增任务 {{count}}", &[("count", &tasks_cnt)]),
    ];
    if summary.tasks_updated > 0 {
        let cnt = summary.tasks_updated.to_string();
        parts.push(i18n::tr_zh_fmt_str("同步更新 {{count}}", &[("count", &cnt)]));
    }
    if summary.steps_imported > 0 {
        let cnt = summary.steps_imported.to_string();
        parts.push(i18n::tr_zh_fmt_str("子步骤 {{count}}", &[("count", &cnt)]));
    }
    if summary.attachments_imported > 0 {
        let cnt = summary.attachments_imported.to_string();
        parts.push(i18n::tr_zh_fmt_str("附件 {{count}}", &[("count", &cnt)]));
    }
    if summary.skipped_duplicates > 0 && summary.tasks_updated == 0 {
        let cnt = summary.skipped_duplicates.to_string();
        parts.push(i18n::tr_zh_fmt_str("跳过重复 {{count}}", &[("count", &cnt)]));
    }
    let summary_joined = parts.join(" · ");
    i18n::tr_zh_fmt_str(
        "{{prefix}}：{{summary}}",
        &[("prefix", prefix), ("summary", &summary_joined)],
    )
}

pub struct TodoAppView {
    pub(super) store: TodoStore,
    pub(super) dark: bool,
    pub(super) accent: String,
    pub(super) surface_material: crate::theme_bridge::SurfaceMaterial,
    pub(super) last_locale_code: String,
    pub(super) active_view: String,
    pub(super) search_query: String,
    pub(super) selected_task_id: Option<String>,
    pub(super) show_completed: bool,
    pub(super) status_notice: Option<String>,

    // 保持在顶部（画中画专注微窗）状态、覆盖式导航抽屉与几何记忆
    pub(super) compact_topmost: bool,
    pub(super) sidebar_drawer_open: bool,
    saved_normal_rect: Arc<Mutex<Option<SavedWindowRect>>>,

    // 弹出面板 / 内联重命名 / 菜单状态
    pub(super) active_popover: ActivePopover,
    pub(super) more_menu_sort_expanded: bool,
    pub(super) more_menu_delete_confirm: bool,
    pub(super) ctx_menu_group_expanded: bool,
    pub(super) renaming_list_id: Option<String>,
    pub(super) renaming_group_id: Option<String>,
    /// 看板状态列原地重命名草稿：(board_id, status_id)
    pub(super) renaming_kanban_status: Option<(String, String)>,
    /// 看板列头「+」指定的新任务落位列 ID（底部添加任务后自动落入该列）
    pub(super) kanban_add_target: Option<String>,
    pub(super) completed_visible_limit: usize,
    pub(super) move_list_filter: String,
    /// 仅供命令行预览截屏的临时主题覆盖（绝不写回用户真实数据库）
    pub(super) preview_theme_override: Option<String>,

    // 提醒自定义草稿状态与校验错误
    pub(super) rem_custom_date: NaiveDate,
    pub(super) rem_custom_hour: u32,
    pub(super) rem_custom_minute: u32,
    pub(super) rem_input_error: Option<String>,

    // 重复自定义草稿状态
    pub(super) rec_custom_rule: RecurrenceRule,
    pub(super) rec_custom_interval: u32,
    pub(super) rec_custom_weekdays: Vec<u8>,

    // Microsoft To Do 双通道导入状态
    pub(super) import_panel_open: bool,
    pub(super) detected_ms_dbs: Vec<DetectedMicrosoftTodoDb>,
    pub(super) browsing_import_file: bool,
    pub(super) last_import_summary: Option<ImportSummary>,
    pub(super) import_error: Option<String>,
    pub(super) import_warnings_expanded: bool,

    // 统一异步 RPC 回调结果队列
    async_outcomes: Arc<Mutex<Vec<AsyncTodoOutcome>>>,

    // 根焦点锚点（#284 根治：点击任务/导航/空白区或按 Esc 时立即释放输入框粘滞焦点回根容器）
    pub(super) root_focus: FocusHandle,

    // 受控输入状态
    pub(super) search_input: Entity<InputState>,
    pub(super) new_task_input: Entity<TextareaState>,
    pub(super) new_list_input: Entity<InputState>,
    pub(super) new_step_input: Entity<InputState>,
    pub(super) detail_title_input: Entity<TextareaState>,
    pub(super) detail_note_input: Entity<TextareaState>,
    pub(super) assignee_input: Entity<InputState>,
    pub(super) rename_list_input: Entity<InputState>,
    pub(super) rename_group_input: Entity<InputState>,
    pub(super) rename_status_input: Entity<InputState>,
    pub(super) move_list_search_input: Entity<InputState>,
    pub(super) rem_date_input: Entity<InputState>,
    pub(super) rem_time_input: Entity<InputState>,
    pub(super) detail_sync_dirty: bool,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for TodoAppView {
    fn focus_handle(&self, _cx: &gpui_kit::App) -> FocusHandle {
        self.root_focus.clone()
    }
}

impl TodoAppView {
    pub fn new(
        initial_view: Option<String>,
        initial_task_id: Option<String>,
        dark: bool,
        accent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> Self {
        let mut store = TodoStore::open_with_lock_timeout(
            TodoStore::default_data_dir(),
            tools3000_todo_engine::store::UI_LOCK_RETRY_DEADLINE_MS,
        )
        .unwrap_or_else(|_| {
            let tmp = std::env::temp_dir().join("tools3000_todo_fallback");
            TodoStore::open(tmp).expect("fallback todo store")
        });
        store.refresh_my_day_for_today(&today_iso_date());

        let search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh("搜索任务、跟进人、备注或 #标签..."))
        });
        let new_task_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(i18n::tr_zh("添加任务（Enter 创建，Shift+Enter 换行）"))
                .soft_wrap(true)
                .auto_grow(1, 6)
        });
        let new_list_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(i18n::tr_zh("新建列表")));
        let new_step_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh("添加步骤，回车确认..."))
        });
        let detail_title_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(i18n::tr_zh("任务标题（支持换行与多行代码片段）"))
                .soft_wrap(true)
                .auto_grow(1, 8)
        });
        let detail_note_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(i18n::tr_zh("记录灵感、链接或执行细节..."))
                .soft_wrap(true)
                .auto_grow(4, 14)
        });
        let assignee_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh("输入姓名或角色，回车确认..."))
        });
        let rename_list_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh("输入新的清单名称，回车保存..."))
        });
        let rename_group_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh("输入分组名称，回车保存..."))
        });
        let rename_status_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh("输入状态列名称，回车保存..."))
        });
        let now = Local::now();
        let (init_rem_date, init_rem_hour, init_rem_minute) = default_next_reminder_dt(now);
        let init_rem_date_str = init_rem_date.format("%Y-%m-%d").to_string();
        let init_rem_time_str = format!("{init_rem_hour:02}:{init_rem_minute:02}");
        let root_focus = cx.focus_handle();

        let move_list_search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh("搜索目标清单..."))
        });
        let rem_date_input = cx.new(|cx| {
            let mut st = InputState::new(window, cx).placeholder("YYYY-MM-DD");
            st.set_value(init_rem_date_str, window, cx);
            st
        });
        let rem_time_input = cx.new(|cx| {
            let mut st = InputState::new(window, cx).placeholder("HH:MM");
            st.set_value(init_rem_time_str, window, cx);
            st
        });

        let mut subs = Vec::new();
        subs.push(cx.subscribe_in(
            &search_input,
            window,
            |this, state, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.search_query = state.read(cx).value().to_string();
                    cx.notify();
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &move_list_search_input,
            window,
            |this, state, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Change) {
                    this.move_list_filter = state.read(cx).value().to_string();
                    cx.notify();
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &new_list_input,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    let name = state.read(cx).value().trim().to_string();
                    if !name.is_empty() {
                        match this.store.create_list(&name, "blue", "list") {
                            Ok(list) => {
                                this.active_view = list.id;
                                this.completed_visible_limit = COMPLETED_PAGE_STEP;
                                this.sidebar_drawer_open = false;
                                this.status_notice = Some(i18n::tr_zh_fmt_str(
                                    "已新建列表「{{name}}」",
                                    &[("name", name.as_str())],
                                ));
                                state.update(cx, |s, cx| s.set_value("", window, cx));
                            }
                            Err(e) => this.report_store_error(&e),
                        }
                        cx.notify();
                    }
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &new_step_input,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    let title = state.read(cx).value().trim().to_string();
                    if !title.is_empty() {
                        if let Some(tid) = this.selected_task_id.clone() {
                            match this.store.add_step(&tid, &title) {
                                Ok(_) => state.update(cx, |s, cx| s.set_value("", window, cx)),
                                Err(e) => this.report_store_error(&e),
                            }
                        }
                        cx.notify();
                    }
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &detail_title_input,
            window,
            |this, state, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Blur | InputEvent::Change) {
                    let title = state
                        .read(cx)
                        .value()
                        .replace("\r\n", "\n")
                        .replace('\r', "\n");
                    let trimmed = title.trim();
                    if !trimmed.is_empty() {
                        if let Some(tid) = this.selected_task_id.clone() {
                            let unchanged = this
                                .store
                                .get_task(&tid)
                                .map(|t| t.title == trimmed)
                                .unwrap_or(true);
                            if !unchanged {
                                if let Err(e) = this
                                    .store
                                    .update_task_details(&tid, Some(trimmed), None, None, None)
                                {
                                    this.report_store_error(&e);
                                }
                                cx.notify();
                            }
                        }
                    }
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &detail_note_input,
            window,
            |this, state, ev: &InputEvent, _, cx| {
                if matches!(ev, InputEvent::Blur | InputEvent::Change) {
                    let note = state.read(cx).value().to_string();
                    if let Some(tid) = this.selected_task_id.clone() {
                        let unchanged = this
                            .store
                            .get_task(&tid)
                            .map(|t| t.note == note)
                            .unwrap_or(true);
                        if !unchanged {
                            if let Err(e) = this
                                .store
                                .update_task_details(&tid, None, Some(&note), None, None)
                            {
                                this.report_store_error(&e);
                            }
                            cx.notify();
                        }
                    }
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &assignee_input,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    let name = state.read(cx).value().trim().to_string();
                    if let Some(tid) = this.selected_task_id.clone() {
                        match this.store.set_task_assignee(&tid, &name) {
                            Ok(_) => {
                                this.status_notice = Some(if name.is_empty() {
                                    i18n::tr_zh_str("已清除跟进人")
                                } else {
                                    i18n::tr_zh_fmt_str(
                                        "已指派跟进人：{{name}}",
                                        &[("name", name.as_str())],
                                    )
                                });
                            }
                            Err(e) => this.report_store_error(&e),
                        }
                    }
                    this.active_popover = ActivePopover::None;
                    this.release_input_focus(window, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &rename_list_input,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    let name = state.read(cx).value().trim().to_string();
                    this.commit_rename_list(&name, cx);
                    if matches!(ev, InputEvent::PressEnter { .. }) {
                        this.release_input_focus(window, cx);
                    }
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &rename_group_input,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    let name = state.read(cx).value().trim().to_string();
                    this.commit_rename_group(&name, cx);
                    if matches!(ev, InputEvent::PressEnter { .. }) {
                        this.release_input_focus(window, cx);
                    }
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &rename_status_input,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    let name = state.read(cx).value().trim().to_string();
                    this.commit_rename_kanban_status(&name, cx);
                    if matches!(ev, InputEvent::PressEnter { .. }) {
                        this.release_input_focus(window, cx);
                    }
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &rem_date_input,
            window,
            |this, state, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    let raw = state.read(cx).value().to_string();
                    if let Some(d) = parse_custom_date_ymd(&raw) {
                        this.rem_custom_date = d;
                        this.rem_input_error = None;
                        cx.notify();
                    }
                }
                InputEvent::PressEnter { .. } => {
                    this.apply_custom_reminder_from_inputs(window, cx);
                }
                _ => {}
            },
        ));
        subs.push(cx.subscribe_in(
            &rem_time_input,
            window,
            |this, state, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    let raw = state.read(cx).value().to_string();
                    if let Some((h, m)) = parse_custom_time_hhmm(&raw) {
                        this.rem_custom_hour = h;
                        this.rem_custom_minute = m;
                        this.rem_input_error = None;
                        cx.notify();
                    }
                }
                InputEvent::PressEnter { .. } => {
                    this.apply_custom_reminder_from_inputs(window, cx);
                }
                _ => {}
            },
        ));

        // 窗口级按键拦截：
        // - 快速添加栏纯 Enter 提交，Shift+Enter 放行给 Textarea 插入真实换行；
        // - Alt+Up 切换「保持在顶部」画中画模式；
        // - Esc 逐级关闭浮层 / 取消重命名 / 首次仅退出输入焦点 / 再次收起抽屉与详情；
        // - 非输入态：Ctrl+T 切换我的一天 / F2 重命名清单 / Delete 删除选中任务 / Ctrl+V 粘贴附件。
        let todo_win_handle = window.window_handle();
        let weak_self = cx.entity().downgrade();
        subs.push(cx.intercept_keystrokes(move |ev, window, cx| {
            if window.window_handle() != todo_win_handle {
                return;
            }
            let key = ev.keystroke.key.as_str();
            let mods = ev.keystroke.modifiers;
            let Some(ent) = weak_self.upgrade() else {
                return;
            };
            let mut handled = false;
            ent.update(cx, |view, cx| {
                if key == "enter"
                    && !mods.shift
                    && !mods.control
                    && !mods.alt
                    && view.new_task_input.focus_handle(cx).is_focused(window)
                {
                    let raw = view.new_task_input.read(cx).value().trim().to_string();
                    if !raw.is_empty() {
                        if view.add_new_task(&raw) {
                            view.new_task_input
                                .update(cx, |s, cx| s.set_value("", window, cx));
                        }
                        cx.notify();
                    }
                    handled = true;
                } else if mods.alt && !mods.control && !mods.shift && key == "up" {
                    view.toggle_compact_topmost(cx);
                    handled = true;
                } else if key == "escape" && !mods.control && !mods.alt {
                    if view.renaming_kanban_status.is_some() {
                        view.renaming_kanban_status = None;
                        view.release_input_focus(window, cx);
                        handled = true;
                    } else {
                    match resolve_todo_escape_action(
                        !matches!(view.active_popover, ActivePopover::None),
                        view.renaming_list_id.is_some(),
                        view.renaming_group_id.is_some(),
                        view.is_any_text_input_focused(window, cx),
                        view.sidebar_drawer_open,
                        view.import_panel_open,
                        view.selected_task_id.is_some(),
                    ) {
                        TodoEscapeAction::ClosePopoverAndReleaseFocus => {
                            view.active_popover = ActivePopover::None;
                            view.more_menu_delete_confirm = false;
                            view.ctx_menu_group_expanded = false;
                            view.rem_input_error = None;
                            view.release_input_focus(window, cx);
                            handled = true;
                        }
                        TodoEscapeAction::CancelRenameListAndReleaseFocus => {
                            view.renaming_list_id = None;
                            view.release_input_focus(window, cx);
                            handled = true;
                        }
                        TodoEscapeAction::CancelRenameGroupAndReleaseFocus => {
                            view.renaming_group_id = None;
                            view.release_input_focus(window, cx);
                            handled = true;
                        }
                        TodoEscapeAction::ReleaseInputFocusOnly => {
                            view.release_input_focus(window, cx);
                            handled = true;
                        }
                        TodoEscapeAction::CloseSidebarDrawer => {
                            view.sidebar_drawer_open = false;
                            cx.notify();
                            handled = true;
                        }
                        TodoEscapeAction::CloseImportPanel => {
                            view.import_panel_open = false;
                            cx.notify();
                            handled = true;
                        }
                        TodoEscapeAction::CloseDetailPane => {
                            view.selected_task_id = None;
                            cx.notify();
                            handled = true;
                        }
                        TodoEscapeAction::None => {}
                    }
                    }
                } else if !view.is_any_text_input_focused(window, cx) {
                    if mods.control && !mods.alt && !mods.shift && key.eq_ignore_ascii_case("v") {
                        if let Some(tid) = view.selected_task_id.clone() {
                            view.trigger_paste_clipboard_attachment(&tid, cx);
                            handled = true;
                        }
                    } else if mods.control
                        && !mods.alt
                        && !mods.shift
                        && key.eq_ignore_ascii_case("t")
                    {
                        if let Some(tid) = view.selected_task_id.clone() {
                            match view.store.toggle_my_day(&tid) {
                                Ok(_) => {
                                    view.status_notice =
                                        Some(i18n::tr_zh_str("已切换任务「我的一天」状态"));
                                }
                                Err(e) => view.report_store_error(&e),
                            }
                            cx.notify();
                            handled = true;
                        }
                    } else if !mods.control
                        && !mods.alt
                        && !mods.shift
                        && key.eq_ignore_ascii_case("f2")
                    {
                        if view.is_active_view_custom_list() {
                            view.begin_rename_active_list(window, cx);
                            handled = true;
                        }
                    } else if !mods.control
                        && !mods.alt
                        && !mods.shift
                        && key.eq_ignore_ascii_case("delete")
                    {
                        if let Some(tid) = view.selected_task_id.clone() {
                            match view.store.delete_task(&tid) {
                                Ok(_) => {
                                    view.selected_task_id = None;
                                    view.status_notice = Some(i18n::tr_zh_str("已删除选中任务"));
                                }
                                Err(e) => view.report_store_error(&e),
                            }
                            cx.notify();
                            handled = true;
                        }
                    }
                }
            });
            if handled {
                cx.stop_propagation();
            }
        }));

        // 外部 CLI (`t3k todo`) / 跨进程热刷新监听：
        // - 窗口隐藏或最小化时直接跳过 fs::metadata 磁盘探测，实现后台零扫盘唤醒；
        // - 窗口重新显现/取消最小化时立即同步一次外部 CLI 变更，确保切回即见最新数据。
        cx.spawn(async move |this, cx| {
            let mut was_inactive = false;
            loop {
                cx.background_executor()
                    .timer(Duration::from_millis(EXTERNAL_SYNC_POLL_INTERVAL_MS))
                    .await;
                if !is_own_window_visible_and_unminimized(TODO_WINDOW_TITLE) {
                    if this.upgrade().is_none() {
                        break;
                    }
                    was_inactive = true;
                    continue;
                }
                let resumed = std::mem::take(&mut was_inactive);
                let ok = this
                    .update(cx, |view, cx| {
                        if view.store.sync_from_disk_if_changed() {
                            view.reconcile_after_store_reload(cx);
                        } else if resumed {
                            view.store.refresh_my_day_for_today(&today_iso_date());
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !ok {
                    break;
                }
            }
        })
        .detach();

        // 独立无宿主调试模式下，每 15 秒轻检一次到点提醒用于状态栏实时反馈
        if !is_ipc_connected() {
            cx.spawn(async move |this, cx| loop {
                cx.background_executor().timer(Duration::from_secs(15)).await;
                let ok = this
                    .update(cx, |view, cx| {
                        let due = view.store.query_due_reminders(now_unix_ms());
                        if let Some(first) = due.first() {
                            let summary = first.title.lines().next().unwrap_or(&first.title);
                            view.status_notice = Some(i18n::tr_zh_fmt_str(
                                "待办提醒到点：{{title}}",
                                &[("title", summary)],
                            ));
                            cx.notify();
                        }
                    })
                    .is_ok();
                if !ok {
                    break;
                }
            })
            .detach();
        }

        let mut resolved_view = Self::normalize_view_id(initial_view.as_deref());
        let mut selected_task_id = initial_task_id
            .filter(|id| !id.trim().is_empty() && store.get_task(id).is_some());
        if selected_task_id.is_none() && std::env::args().any(|a| a == "--select-first") {
            let pick = store
                .database()
                .tasks
                .iter()
                .find(|t| !t.completed && !t.note.trim().is_empty())
                .or_else(|| store.database().tasks.iter().find(|t| !t.completed))
                .or_else(|| store.database().tasks.first());
            if let Some(t) = pick {
                if !t.list_id.trim().is_empty() {
                    resolved_view = t.list_id.clone();
                } else {
                    resolved_view = LIST_ALL.to_string();
                }
                selected_task_id = Some(t.id.clone());
            }
        }
        let detail_sync_dirty = selected_task_id.is_some();

        let mut view = Self {
            store,
            dark,
            accent,
            surface_material: crate::theme_bridge::current_surface_material(),
            last_locale_code: i18n::locale_code(),
            active_view: resolved_view,
            search_query: String::new(),
            selected_task_id,
            show_completed: false,
            status_notice: None,
            compact_topmost: false,
            sidebar_drawer_open: false,
            saved_normal_rect: Arc::new(Mutex::new(None)),
            active_popover: ActivePopover::None,
            more_menu_sort_expanded: false,
            more_menu_delete_confirm: false,
            ctx_menu_group_expanded: false,
            renaming_list_id: None,
            renaming_group_id: None,
            renaming_kanban_status: None,
            kanban_add_target: None,
            completed_visible_limit: COMPLETED_PAGE_STEP,
            move_list_filter: String::new(),
            preview_theme_override: None,
            rem_custom_date: init_rem_date,
            rem_custom_hour: init_rem_hour,
            rem_custom_minute: init_rem_minute,
            rem_input_error: None,
            rec_custom_rule: RecurrenceRule::Weekly,
            rec_custom_interval: 1,
            rec_custom_weekdays: Vec::new(),
            import_panel_open: false,
            detected_ms_dbs: Vec::new(),
            browsing_import_file: false,
            last_import_summary: None,
            import_error: None,
            import_warnings_expanded: false,
            async_outcomes: Arc::new(Mutex::new(Vec::new())),
            root_focus,
            search_input,
            new_task_input,
            new_list_input,
            new_step_input,
            detail_title_input,
            detail_note_input,
            assignee_input,
            rename_list_input,
            rename_group_input,
            rename_status_input,
            move_list_search_input,
            rem_date_input,
            rem_time_input,
            detail_sync_dirty,
            _subscriptions: subs,
        };
        // #280-1：主窗打开默认自动聚焦添加任务框（若显式定位到某条任务，则保留任务根焦点）
        if view.selected_task_id.is_none() {
            view.focus_quick_add(window, cx);
        } else {
            view.release_input_focus(window, cx);
        }
        view
    }

    fn refresh_input_placeholders(&self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_input.update(cx, |s, cx| {
            s.set_placeholder(
                i18n::tr_zh("搜索任务、跟进人、备注或 #标签..."),
                window,
                cx,
            );
        });
        self.new_task_input.update(cx, |s, cx| {
            s.set_placeholder(
                i18n::tr_zh("添加任务（Enter 创建，Shift+Enter 换行）"),
                window,
                cx,
            );
        });
        self.new_list_input.update(cx, |s, cx| {
            s.set_placeholder(i18n::tr_zh("新建列表"), window, cx);
        });
        self.new_step_input.update(cx, |s, cx| {
            s.set_placeholder(i18n::tr_zh("添加步骤，回车确认..."), window, cx);
        });
        self.detail_title_input.update(cx, |s, cx| {
            s.set_placeholder(
                i18n::tr_zh("任务标题（支持换行与多行代码片段）"),
                window,
                cx,
            );
        });
        self.detail_note_input.update(cx, |s, cx| {
            s.set_placeholder(i18n::tr_zh("记录灵感、链接或执行细节..."), window, cx);
        });
        self.assignee_input.update(cx, |s, cx| {
            s.set_placeholder(i18n::tr_zh("输入姓名或角色，回车确认..."), window, cx);
        });
        self.rename_list_input.update(cx, |s, cx| {
            s.set_placeholder(i18n::tr_zh("输入新的清单名称，回车保存..."), window, cx);
        });
        self.rename_group_input.update(cx, |s, cx| {
            s.set_placeholder(i18n::tr_zh("输入分组名称，回车保存..."), window, cx);
        });
        self.rename_status_input.update(cx, |s, cx| {
            s.set_placeholder(i18n::tr_zh("输入状态列名称，回车保存..."), window, cx);
        });
        self.move_list_search_input.update(cx, |s, cx| {
            s.set_placeholder(i18n::tr_zh("搜索目标清单..."), window, cx);
        });
    }

    fn normalize_view_id(raw: Option<&str>) -> String {
        let Some(r) = raw.map(str::trim).filter(|s| !s.is_empty()) else {
            return LIST_MY_DAY.to_string();
        };
        match r.to_ascii_lowercase().as_str() {
            "my_day" | "myday" => LIST_MY_DAY.to_string(),
            "important" => LIST_IMPORTANT.to_string(),
            "planned" => LIST_PLANNED.to_string(),
            "assigned" | "delegated" => LIST_ASSIGNED.to_string(),
            "all" => LIST_ALL.to_string(),
            "tasks" | "inbox" => LIST_TASKS.to_string(),
            "completed" => LIST_COMPLETED.to_string(),
            "global_board" | "global_kanban" | "kanban_global" | "kanban" => {
                LIST_GLOBAL_BOARD.to_string()
            }
            _ => r.to_string(),
        }
    }

    /// 将焦点自动定位到主窗「添加任务」输入框（若位于「已完成」归档视图则落回根焦点）
    pub fn focus_quick_add(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if self.active_view == LIST_COMPLETED {
            self.release_input_focus(window, cx);
            return;
        }
        self.new_task_input.update(cx, |s, cx| s.focus(window, cx));
        cx.notify();
    }

    /// 安全将键盘焦点从任意文本输入框释放回根容器，使 Delete / Ctrl+T / Ctrl+V / F2 立即可用
    pub fn release_input_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.root_focus, cx);
        cx.notify();
    }

    fn is_any_text_input_focused(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.search_input.focus_handle(cx).is_focused(window)
            || self.new_task_input.focus_handle(cx).is_focused(window)
            || self.new_list_input.focus_handle(cx).is_focused(window)
            || self.new_step_input.focus_handle(cx).is_focused(window)
            || self.detail_title_input.focus_handle(cx).is_focused(window)
            || self.detail_note_input.focus_handle(cx).is_focused(window)
            || self.assignee_input.focus_handle(cx).is_focused(window)
            || self.rename_list_input.focus_handle(cx).is_focused(window)
            || self.rename_group_input.focus_handle(cx).is_focused(window)
            || self.rename_status_input.focus_handle(cx).is_focused(window)
            || self.move_list_search_input.focus_handle(cx).is_focused(window)
            || self.rem_date_input.focus_handle(cx).is_focused(window)
            || self.rem_time_input.focus_handle(cx).is_focused(window)
    }

    pub fn set_appearance(
        &mut self,
        dark: bool,
        accent: String,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let mat = crate::theme_bridge::current_surface_material();
        if self.dark == dark && self.accent == accent && self.surface_material == mat {
            return;
        }
        self.dark = dark;
        self.accent = accent.clone();
        self.surface_material = mat;
        apply_gpui_theme(dark, &accent, Some(window), cx);
        crate::host_router::push_host_command(crate::host_router::HostUiCommand::SetAppearance {
            dark: Some(dark),
            accent: Some(accent),
            surface_material: Some(mat.as_str().to_string()),
            ui_scale: None,
            lang: None,
            resolved_lang: None,
            active_custom_pack_id: None,
            is_rtl: None,
        });
        cx.notify();
    }

    pub fn sync_appearance_from_host(
        &mut self,
        dark: bool,
        accent: String,
        material: crate::theme_bridge::SurfaceMaterial,
        cx: &mut Context<Self>,
    ) {
        if self.dark == dark && self.accent == accent && self.surface_material == material {
            return;
        }
        self.dark = dark;
        self.accent = accent;
        self.surface_material = material;
        cx.notify();
    }

    pub(super) fn report_store_error(&mut self, err: &str) {
        let friendly = friendly_backend_error(err);
        self.status_notice = Some(if friendly == err.trim() {
            i18n::tr_zh_str("保存失败")
        } else {
            friendly
        });
    }

    fn reconcile_after_store_reload(&mut self, cx: &mut Context<Self>) {
        if let Some(sel) = self.selected_task_id.as_deref() {
            if self.store.get_task(sel).is_none() {
                self.selected_task_id = None;
            } else {
                self.detail_sync_dirty = true;
            }
        }
        let is_builtin = matches!(
            self.active_view.as_str(),
            LIST_MY_DAY | LIST_IMPORTANT | LIST_PLANNED | LIST_ASSIGNED | LIST_ALL | LIST_TASKS
                | LIST_COMPLETED | LIST_GLOBAL_BOARD
        );
        if !is_builtin
            && !self
                .store
                .database()
                .lists
                .iter()
                .any(|l| l.id == self.active_view)
        {
            self.active_view = LIST_MY_DAY.to_string();
        }
        if let Some((board_id, _)) = self.renaming_kanban_status.clone() {
            if board_id != LIST_GLOBAL_BOARD
                && !self.store.database().lists.iter().any(|l| l.id == board_id)
            {
                self.renaming_kanban_status = None;
            }
        }
        cx.notify();
    }

    pub fn reload_store(&mut self, cx: &mut Context<Self>) {
        if self.store.reload_from_disk().is_ok() {
            self.reconcile_after_store_reload(cx);
        } else {
            cx.notify();
        }
    }

    pub fn switch_view(
        &mut self,
        view_name: Option<String>,
        task_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reload_store(cx);
        if let Some(raw) = view_name {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                let next_view = Self::normalize_view_id(Some(trimmed));
                if next_view != self.active_view {
                    self.kanban_add_target = None;
                    self.renaming_kanban_status = None;
                }
                self.active_view = next_view;
                self.completed_visible_limit = COMPLETED_PAGE_STEP;
                self.status_notice = None;
            }
        }
        let mut targeted_task = false;
        if let Some(tid) = task_id {
            let trimmed = tid.trim();
            if !trimmed.is_empty() && self.store.get_task(trimmed).is_some() {
                self.selected_task_id = Some(trimmed.to_string());
                self.detail_sync_dirty = true;
                targeted_task = true;
            }
        }
        if targeted_task {
            self.release_input_focus(window, cx);
        } else {
            self.focus_quick_add(window, cx);
        }
    }

    pub fn toggle_compact_topmost(&mut self, cx: &mut Context<Self>) {
        let next = !self.compact_topmost;
        self.compact_topmost = next;
        self.sidebar_drawer_open = false;
        self.active_popover = ActivePopover::None;
        self.more_menu_delete_confirm = false;
        if next {
            self.import_panel_open = false;
            self.selected_task_id = None;
            self.status_notice = Some(i18n::tr_zh_str(
                "已进入置顶微窗模式（按 Alt+向上 恢复完整窗口）",
            ));
            let slot = self.saved_normal_rect.clone();
            cx.spawn(async move |_, _| {
                if let Some(saved) =
                    enter_compact_topmost_window(TODO_WINDOW_TITLE, COMPACT_WIDTH_DIP, COMPACT_HEIGHT_DIP)
                {
                    if let Ok(mut g) = slot.lock() {
                        *g = Some(saved);
                    }
                }
            })
            .detach();
        } else {
            self.status_notice = Some(i18n::tr_zh_str("已退出置顶微窗并恢复原窗口"));
            let saved = self
                .saved_normal_rect
                .lock()
                .ok()
                .and_then(|mut g| g.take());
            cx.spawn(async move |_, _| {
                let _ = exit_compact_topmost_window(TODO_WINDOW_TITLE, saved);
            })
            .detach();
        }
        cx.notify();
    }

    /// 供命令行预览 (`--todo-compact` / `--todo-drawer` / `--todo-more` / `--todo-detail` / `--todo-preview-theme`) 自动化验收使用
    #[allow(clippy::too_many_arguments)]
    pub fn apply_preview_flags(
        &mut self,
        compact: bool,
        open_drawer: bool,
        open_more: bool,
        select_first: bool,
        open_popover: Option<&str>,
        preview_theme: Option<&str>,
        cx: &mut Context<Self>,
    ) {
        if let Some(th) = preview_theme.map(str::trim).filter(|s| !s.is_empty()) {
            self.preview_theme_override = Some(th.to_string());
        }
        if select_first {
            let (active, done) = self.query_visible_tasks();
            if let Some(first) = active.first().or_else(|| done.first()) {
                self.selected_task_id = Some(first.id.clone());
                self.detail_sync_dirty = true;
            }
        }
        if open_more {
            self.active_popover = ActivePopover::ListMoreMenu;
        } else if let Some(pop) = open_popover {
            let today = Local::now().date_naive();
            self.active_popover = match pop {
                "reminder" => ActivePopover::Reminder,
                "duedate" => ActivePopover::DueDate {
                    year: today.year(),
                    month: today.month(),
                },
                "recurrence" => ActivePopover::Recurrence,
                "assignee" => ActivePopover::Assignee,
                "taskmenu" => {
                    let (active, done) = self.query_visible_tasks();
                    let target_id = self
                        .selected_task_id
                        .clone()
                        .or_else(|| active.first().or_else(|| done.first()).map(|t| t.id.clone()));
                    if let Some(tid) = target_id {
                        ActivePopover::TaskContextMenu {
                            task_id: tid,
                            anchor: (380.0, 210.0),
                            move_sub_open: true,
                        }
                    } else {
                        ActivePopover::None
                    }
                }
                "listmenu" => {
                    if let Some(first_list) = self.store.database().lists.first() {
                        ActivePopover::SidebarListMenu {
                            list_id: first_list.id.clone(),
                            list_name: first_list.name.clone(),
                            anchor: (128.0, 290.0),
                        }
                    } else {
                        ActivePopover::None
                    }
                }
                _ => ActivePopover::None,
            };
        }
        if compact && !self.compact_topmost {
            self.toggle_compact_topmost(cx);
        }
        if open_drawer {
            self.sidebar_drawer_open = true;
        }
        cx.notify();
    }

    pub(super) fn is_active_view_custom_list(&self) -> bool {
        self.store
            .database()
            .lists
            .iter()
            .any(|l| l.id == self.active_view)
    }

    pub(super) fn toggle_popover(&mut self, next: ActivePopover, cx: &mut Context<Self>) {
        if self.active_popover == next {
            self.active_popover = ActivePopover::None;
        } else {
            self.active_popover = next;
        }
        self.more_menu_delete_confirm = false;
        self.rem_input_error = None;
        cx.notify();
    }

    pub(super) fn begin_rename_active_list(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        if !self.is_active_view_custom_list() {
            return;
        }
        let cur_name = self
            .store
            .database()
            .lists
            .iter()
            .find(|l| l.id == self.active_view)
            .map(|l| l.name.clone())
            .unwrap_or_default();
        self.active_popover = ActivePopover::None;
        self.renaming_list_id = Some(self.active_view.clone());
        self.rename_list_input.update(cx, |s, cx| {
            s.set_value(cur_name, window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    fn commit_rename_list(&mut self, new_name: &str, cx: &mut Context<Self>) {
        let Some(lid) = self.renaming_list_id.take() else {
            return;
        };
        let clean = new_name.trim();
        if !clean.is_empty() {
            match self.store.rename_list(&lid, clean) {
                Ok(Some(updated)) => {
                    self.status_notice = Some(i18n::tr_zh_fmt_str(
                        "已重命名为「{{name}}」",
                        &[("name", updated.name.as_str())],
                    ));
                }
                Ok(None) => {}
                Err(e) => self.report_store_error(&e),
            }
        }
        cx.notify();
    }

    pub(super) fn begin_rename_group(
        &mut self,
        group_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cur_name = self
            .store
            .database()
            .groups
            .iter()
            .find(|g| g.id == group_id)
            .map(|g| g.name.clone())
            .unwrap_or_default();
        self.active_popover = ActivePopover::None;
        self.renaming_group_id = Some(group_id.to_string());
        self.rename_group_input.update(cx, |s, cx| {
            s.set_value(cur_name, window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    fn commit_rename_group(&mut self, new_name: &str, cx: &mut Context<Self>) {
        let Some(gid) = self.renaming_group_id.take() else {
            return;
        };
        let clean = new_name.trim();
        if !clean.is_empty() {
            match self.store.rename_group(&gid, clean) {
                Ok(Some(updated)) => {
                    self.status_notice = Some(i18n::tr_zh_fmt_str(
                        "已重命名分组为「{{name}}」",
                        &[("name", updated.name.as_str())],
                    ));
                }
                Ok(None) => {}
                Err(e) => self.report_store_error(&e),
            }
        }
        cx.notify();
    }

    fn spawn_async_outcome_poller(&self, cx: &mut Context<Self>, max_ticks: usize) {
        cx.spawn(async move |this, cx| {
            for _ in 0..max_ticks {
                cx.background_executor()
                    .timer(Duration::from_millis(50))
                    .await;
                let mut drained_any = false;
                let ok = this
                    .update(cx, |view, cx| {
                        if view.drain_async_outcomes(cx) {
                            drained_any = true;
                        }
                    })
                    .is_ok();
                if !ok || drained_any {
                    break;
                }
            }
        })
        .detach();
    }

    fn push_async_outcome(queue: &Arc<Mutex<Vec<AsyncTodoOutcome>>>, item: AsyncTodoOutcome) {
        if let Ok(mut g) = queue.lock() {
            g.push(item);
        }
    }

    fn drain_async_outcomes(&mut self, cx: &mut Context<Self>) -> bool {
        let items: Vec<AsyncTodoOutcome> = self
            .async_outcomes
            .lock()
            .ok()
            .map(|mut g| g.drain(..).collect())
            .unwrap_or_default();
        if items.is_empty() {
            return false;
        }
        for outcome in items {
            match outcome {
                AsyncTodoOutcome::ImportFileSelected(path_str) => {
                    self.browsing_import_file = false;
                    self.import_error = None;
                    self.import_warnings_expanded = false;
                    match import_from_file(&mut self.store, Path::new(&path_str)) {
                        Ok(summary) => {
                            let prefix = i18n::tr_zh_str("文件导入完成");
                            self.status_notice = Some(format_import_notice(&prefix, &summary));
                            self.last_import_summary = Some(summary);
                            self.detail_sync_dirty = true;
                        }
                        Err(err) => {
                            self.import_error = Some(friendly_backend_error(&err));
                        }
                    }
                }
                AsyncTodoOutcome::ImportFileCanceled => {
                    self.browsing_import_file = false;
                }
                AsyncTodoOutcome::ImportFileFailed(err) => {
                    self.browsing_import_file = false;
                    self.import_error = Some(friendly_backend_error(&err));
                }
                AsyncTodoOutcome::AttachmentsPicked(task_id, paths) => {
                    let mut added = 0usize;
                    for p in paths {
                        if self
                            .store
                            .add_local_file_attachment(&task_id, Path::new(&p), false)
                            .is_ok()
                        {
                            added += 1;
                        }
                    }
                    if added > 0 {
                        let cnt = added.to_string();
                        self.status_notice = Some(i18n::tr_zh_fmt_str(
                            "已挂载 {{count}} 个本地文件引用",
                            &[("count", &cnt)],
                        ));
                    }
                }
                AsyncTodoOutcome::ClipboardAttachmentSaved(task_id, kind, paths) => {
                    let is_managed = kind == "image";
                    let mut added = 0usize;
                    for p in paths {
                        if self
                            .store
                            .add_local_file_attachment(&task_id, Path::new(&p), is_managed)
                            .is_ok()
                        {
                            added += 1;
                        }
                    }
                    if added > 0 {
                        self.status_notice = Some(if is_managed {
                            i18n::tr_zh_str("已将剪贴板截图托管保存至任务附件")
                        } else {
                            let cnt = added.to_string();
                            i18n::tr_zh_fmt_str(
                                "已从剪贴板挂载 {{count}} 个文件引用",
                                &[("count", &cnt)],
                            )
                        });
                    }
                }
                AsyncTodoOutcome::ThemeImagePicked(view_id, img_path) => {
                    let theme_val = format!("image:{img_path}");
                    match self.store.set_view_theme(&view_id, &theme_val) {
                        Ok(()) => {
                            self.status_notice = Some(i18n::tr_zh_str("已应用自定义本地壁纸主题"))
                        }
                        Err(e) => self.report_store_error(&e),
                    }
                }
                AsyncTodoOutcome::ToastNotice(msg) => {
                    self.status_notice = Some(msg);
                }
                AsyncTodoOutcome::ToastError(err) => {
                    self.status_notice = Some(err);
                }
            }
        }
        cx.notify();
        true
    }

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
            let paths: Vec<String> = val
                .get("paths")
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

    pub(super) fn trigger_browse_theme_image(&mut self, view_id: &str, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            self.status_notice = Some(i18n::tr_zh_str(
                "请从 Tools3000 主程序启动待办以选择本地壁纸图片",
            ));
            cx.notify();
            return;
        }
        let vid = view_id.to_string();
        let queue = self.async_outcomes.clone();
        call_rpc("todo", "todo.browseThemeImage", json!({}), move |val| {
            let path = val
                .get("path")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from);
            if let Some(p) = path {
                Self::push_async_outcome(&queue, AsyncTodoOutcome::ThemeImagePicked(vid, p));
            }
        });
        self.spawn_async_outcome_poller(cx, 6000);
    }

    pub(super) fn open_attachment_path(&mut self, path: &str, cx: &mut Context<Self>) {
        if !Path::new(path).exists() {
            self.status_notice = Some(i18n::tr_zh_str("原文件已被移动或删除，无法打开"));
            cx.notify();
            return;
        }
        if is_ipc_connected() {
            let queue = self.async_outcomes.clone();
            call_rpc("todo", "todo.openAttachment", json!({ "path": path }), move |val| {
                if !val.get("success").and_then(Value::as_bool).unwrap_or(false) {
                    Self::push_async_outcome(
                        &queue,
                        AsyncTodoOutcome::ToastError(i18n::tr_zh_str("无法打开附件文件")),
                    );
                }
            });
            self.spawn_async_outcome_poller(cx, 60);
        } else {
            let _ = std::process::Command::new("cmd")
                .args(["/C", "start", "", path])
                .spawn();
        }
    }

    pub(super) fn reveal_attachment_path(&mut self, path: &str, cx: &mut Context<Self>) {
        if !Path::new(path).exists() {
            self.status_notice = Some(i18n::tr_zh_str("原文件已不存在"));
            cx.notify();
            return;
        }
        if is_ipc_connected() {
            call_rpc("todo", "todo.revealAttachment", json!({ "path": path }), |_| {});
        } else {
            let _ = std::process::Command::new("explorer.exe")
                .arg(format!("/select,{path}"))
                .spawn();
        }
    }

    pub(super) fn print_active_list(&mut self, cx: &mut Context<Self>) {
        let (title, _) = self.current_view_meta();
        let (mut tasks, done) = self.query_visible_tasks();
        tasks.extend(done);
        let pal = GpuiPalette::from_tokens(self.dark, &self.accent);
        let resolved = ResolvedListTheme::resolve_for_view(
            &self.active_view,
            &self.store.get_view_theme(&self.active_view),
            pal,
        );
        let html = export_list_to_printable_html(&title, &tasks, &resolved.accent_hex_css);
        if is_ipc_connected() {
            let queue = self.async_outcomes.clone();
            call_rpc("todo", "todo.printHtml", json!({ "html": html }), move |val| {
                if val.get("success").and_then(Value::as_bool).unwrap_or(false) {
                    Self::push_async_outcome(
                        &queue,
                        AsyncTodoOutcome::ToastNotice(i18n::tr_zh_str(
                            "已打开打印预览（支持直接另存为 PDF）",
                        )),
                    );
                } else {
                    Self::push_async_outcome(
                        &queue,
                        AsyncTodoOutcome::ToastError(i18n::tr_zh_str("打开打印页面失败")),
                    );
                }
            });
            self.spawn_async_outcome_poller(cx, 120);
        } else {
            let path = std::env::temp_dir().join(format!("tools3000_todo_print_{}.html", now_unix_ms()));
            if std::fs::write(&path, html).is_ok() {
                let _ = std::process::Command::new("cmd")
                    .args(["/C", "start", "", &path.display().to_string()])
                    .spawn();
                self.status_notice = Some(i18n::tr_zh_str("已生成打印预览页面"));
            }
        }
        cx.notify();
    }

    pub(super) fn email_active_list(&mut self, cx: &mut Context<Self>) {
        let (title, _) = self.current_view_meta();
        let (mut tasks, done) = self.query_visible_tasks();
        tasks.extend(done);
        let body = export_list_to_plain_text(&title, &tasks);
        let subject = i18n::tr_zh_fmt_str("Tools3000 待办清单：{{title}}", &[("title", &title)]);
        if is_ipc_connected() {
            let queue = self.async_outcomes.clone();
            call_rpc(
                "todo",
                "todo.openMailto",
                json!({ "subject": subject, "body": body }),
                move |val| {
                    let ok = val.get("success").and_then(Value::as_bool).unwrap_or(false);
                    let copied = val
                        .get("truncatedCopied")
                        .and_then(Value::as_bool)
                        .unwrap_or(false);
                    if ok {
                        Self::push_async_outcome(
                            &queue,
                            AsyncTodoOutcome::ToastNotice(if copied {
                                i18n::tr_zh_str(
                                    "已打开邮件客户端（清单较长，完整正文已复制，按 Ctrl+V 粘贴）",
                                )
                            } else {
                                i18n::tr_zh_str("已调用默认邮件客户端准备发送列表")
                            }),
                        );
                    } else {
                        Self::push_async_outcome(
                            &queue,
                            AsyncTodoOutcome::ToastError(i18n::tr_zh_str(
                                "未检测到系统默认邮件客户端",
                            )),
                        );
                    }
                },
            );
            self.spawn_async_outcome_poller(cx, 120);
        } else {
            cx.write_to_clipboard(ClipboardItem::new_string(body));
            self.status_notice = Some(i18n::tr_zh_str("已复制邮件正文到剪贴板"));
        }
        cx.notify();
    }

    pub(super) fn copy_active_list_plain_text(&mut self, cx: &mut Context<Self>) {
        let (title, _) = self.current_view_meta();
        let (mut tasks, done) = self.query_visible_tasks();
        tasks.extend(done);
        let text = export_list_to_plain_text(&title, &tasks);
        cx.write_to_clipboard(ClipboardItem::new_string(text.clone()));
        if is_ipc_connected() {
            call_rpc("todo", "todo.copyText", json!({ "text": text }), |_| {});
        }
        self.status_notice = Some(i18n::tr_zh_fmt_str(
            "已复制「{{title}}」日报纯文本到剪贴板",
            &[("title", &title)],
        ));
        cx.notify();
    }

    pub(super) fn create_shortcut_for_list(
        &mut self,
        list_id: &str,
        list_name: &str,
        desktop: bool,
        cx: &mut Context<Self>,
    ) {
        if !is_ipc_connected() {
            self.status_notice = Some(i18n::tr_zh_str(
                "请从 Tools3000 主程序启动待办以创建系统快捷方式",
            ));
            cx.notify();
            return;
        }
        let queue = self.async_outcomes.clone();
        call_rpc(
            "todo",
            "todo.pinListShortcut",
            json!({
                "listId": list_id,
                "listName": list_name,
                "desktop": desktop,
                "reveal": true,
            }),
            move |val| {
                if val.get("success").and_then(Value::as_bool).unwrap_or(false) {
                    Self::push_async_outcome(
                        &queue,
                        AsyncTodoOutcome::ToastNotice(if desktop {
                            i18n::tr_zh_str("已在桌面创建清单直达快捷方式并定位")
                        } else {
                            i18n::tr_zh_str(
                                "已在开始菜单程序目录创建快捷方式（右键可固定到开始屏幕/任务栏）",
                            )
                        }),
                    );
                } else {
                    Self::push_async_outcome(
                        &queue,
                        AsyncTodoOutcome::ToastError(i18n::tr_zh_str("创建快捷方式失败")),
                    );
                }
            },
        );
        self.spawn_async_outcome_poller(cx, 120);
    }

    fn open_or_toggle_import_panel(&mut self, cx: &mut Context<Self>) {
        self.import_panel_open = !self.import_panel_open;
        if self.import_panel_open {
            self.sidebar_drawer_open = false;
            self.rescan_ms_todo_dbs(cx);
        } else {
            cx.notify();
        }
    }

    fn rescan_ms_todo_dbs(&mut self, cx: &mut Context<Self>) {
        self.detected_ms_dbs = detect_microsoft_todo_local_dbs();
        self.import_error = None;
        cx.notify();
    }

    fn run_import_from_ms_db(&mut self, db_path: PathBuf, cx: &mut Context<Self>) {
        self.import_error = None;
        self.import_warnings_expanded = false;
        match import_from_microsoft_todo_sqlite(&mut self.store, &db_path) {
            Ok(summary) => {
                let prefix = i18n::tr_zh_str("导入同步完成");
                self.status_notice = Some(format_import_notice(&prefix, &summary));
                self.last_import_summary = Some(summary);
                self.detail_sync_dirty = true;
            }
            Err(err) => {
                self.import_error = Some(friendly_backend_error(&err));
            }
        }
        cx.notify();
    }

    fn trigger_browse_import_file(&mut self, cx: &mut Context<Self>) {
        if self.browsing_import_file {
            return;
        }
        self.import_error = None;
        if !is_ipc_connected() {
            self.import_error = Some(i18n::tr_zh_str(
                "当前为独立离线模式，请从 Tools3000 主程序启动待办以调用系统文件选择器",
            ));
            cx.notify();
            return;
        }

        self.browsing_import_file = true;
        let queue = self.async_outcomes.clone();
        call_rpc("todo", "todo.browseImportFile", json!({}), move |val| {
            let canceled = val
                .get("canceled")
                .or_else(|| val.get("cancelled"))
                .and_then(Value::as_bool)
                .unwrap_or(false);
            let path = val
                .get("path")
                .or_else(|| val.get("filePath"))
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from);
            let err = val
                .get("error")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
                .map(String::from);

            let outcome = if let Some(p) = path {
                AsyncTodoOutcome::ImportFileSelected(p)
            } else if canceled {
                AsyncTodoOutcome::ImportFileCanceled
            } else if let Some(e) = err {
                AsyncTodoOutcome::ImportFileFailed(e)
            } else {
                AsyncTodoOutcome::ImportFileCanceled
            };
            Self::push_async_outcome(&queue, outcome);
        });
        self.spawn_async_outcome_poller(cx, 6000);
        cx.notify();
    }

    fn add_new_task(&mut self, title: &str) -> bool {
        let normalized_title = title.replace("\r\n", "\n").replace('\r', "\n");
        let list_id = match self.active_view.as_str() {
            LIST_MY_DAY | LIST_IMPORTANT | LIST_PLANNED | LIST_ASSIGNED | LIST_ALL
            | LIST_COMPLETED | LIST_GLOBAL_BOARD => LIST_TASKS.to_string(),
            other => other.to_string(),
        };
        let params = QuickAddParams {
            title: normalized_title,
            list_id,
            in_my_day: self.active_view == LIST_MY_DAY,
            important: self.active_view == LIST_IMPORTANT,
            due_date: if self.active_view == LIST_PLANNED {
                today_iso_date()
            } else {
                String::new()
            },
            assignee: if self.active_view == LIST_ASSIGNED {
                i18n::tr_zh_str("待指派")
            } else {
                String::new()
            },
            ..Default::default()
        };
        match self.store.add_task(params) {
            Ok(task) => {
                // 看板列头「+」指定了目标状态列：新建后立即落入该列并联动完成语义
                if let Some(target_status) = self.kanban_add_target.take() {
                    let board_id = if self.active_view == LIST_GLOBAL_BOARD {
                        LIST_GLOBAL_BOARD.to_string()
                    } else if self.is_active_view_custom_list() {
                        self.active_view.clone()
                    } else {
                        String::new()
                    };
                    if !board_id.is_empty() {
                        if let Err(e) =
                            self.store.set_task_board_status(&task.id, &board_id, &target_status)
                        {
                            self.report_store_error(&e);
                        }
                    }
                }
                let summary = task.title.lines().next().unwrap_or(&task.title);
                self.status_notice = Some(i18n::tr_zh_fmt_str(
                    "已创建任务「{{title}}」",
                    &[("title", summary)],
                ));
                true
            }
            Err(e) => {
                self.report_store_error(&e);
                false
            }
        }
    }

    fn select_task(&mut self, id: &str, window: &mut Window, cx: &mut Context<Self>) {
        // 先释放旧输入框焦点，确保原详情框在旧任务 ID 上安全完成 Blur 落盘而不污染新任务
        if self.is_any_text_input_focused(window, cx) {
            window.focus(&self.root_focus, cx);
        }
        self.selected_task_id = Some(id.to_string());
        self.active_popover = ActivePopover::None;
        self.rem_input_error = None;
        if let Some(task) = self.store.get_task(id).cloned() {
            let title = normalize_line_breaks(&task.title);
            let note = normalize_line_breaks(&task.note);
            self.detail_title_input
                .update(cx, |s, cx| s.set_value(title, window, cx));
            self.detail_note_input
                .update(cx, |s, cx| s.set_value(note, window, cx));
        }
        // #284 根治：点击选中任务行后将焦点归还根容器，使 Delete / Ctrl+T / Ctrl+V / F2 立即可用
        self.release_input_focus(window, cx);
    }

    pub(super) fn current_view_meta(&self) -> (String, &'static str) {
        if !self.search_query.trim().is_empty() {
            return (
                i18n::tr_zh_fmt_str("搜索：{{query}}", &[("query", self.search_query.trim())]),
                "search",
            );
        }
        match self.active_view.as_str() {
            LIST_MY_DAY => (i18n::tr_zh_str("我的一天"), "sun"),
            LIST_IMPORTANT => (i18n::tr_zh_str("重要"), "star"),
            LIST_PLANNED => (i18n::tr_zh_str("已计划"), "calendar"),
            LIST_ASSIGNED => (i18n::tr_zh_str("委派跟进"), "user-check"),
            LIST_ALL => (i18n::tr_zh_str("全部任务"), "layout-grid"),
            LIST_TASKS => (i18n::tr_zh_str("收集箱"), "layers"),
            LIST_COMPLETED => (i18n::tr_zh_str("已完成"), "square-check"),
            LIST_GLOBAL_BOARD => (i18n::tr_zh_str("全局看板"), "columns-3"),
            custom_id => {
                let name = self
                    .store
                    .database()
                    .lists
                    .iter()
                    .find(|l| l.id == custom_id)
                    .map(|l| l.name.clone())
                    .unwrap_or_else(|| i18n::tr_zh_str("清单"));
                (name, "list")
            }
        }
    }

    pub(super) fn query_visible_tasks(&self) -> (Vec<TodoTask>, Vec<TodoTask>) {
        let q = self.search_query.trim();
        let view_id = if !q.is_empty() || self.active_view == LIST_GLOBAL_BOARD {
            LIST_ALL
        } else {
            self.active_view.as_str()
        };
        let all = self.store.query_tasks(view_id, q);
        if self.active_view == LIST_COMPLETED && q.is_empty() {
            (Vec::new(), all)
        } else {
            let active = all.iter().filter(|t| !t.completed).cloned().collect();
            let done = all.iter().filter(|t| t.completed).cloned().collect();
            (active, done)
        }
    }

    fn render_import_panel(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let card = elevated_card(pal)
            .flex_shrink_0()
            .mx(px(18.0))
            .mt(px(10.0))
            .max_h(px(320.0))
            .overflow_hidden()
            .p(px(14.0))
            .gap(px(10.0))
            .child(
                h_dir()
                    .items_center()
                    .justify_between()
                    .gap(px(8.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .gap(px(9.0))
                            .items_center()
                            .child(
                                div()
                                    .size(px(28.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .flex_shrink_0()
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(
                                        lucide_svg("download", 14.5).text_color(pal.text_secondary),
                                    ),
                            )
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(1.5))
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .truncate()
                                            .child(i18n::tr_zh("从 Microsoft To Do 导入")),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh(
                                                "无损迁移清单、主题色、任务、截止日、提醒、重要星标与子步骤",
                                            )),
                                    ),
                            ),
                    )
                    .child(
                        Button::new("close-import-panel")
                            .ghost()
                            .h(crate::typography::spx(BTN_H_COMPACT))
                            .px(crate::typography::spx(7.0))
                            .icon(t3k_btn_icon("x"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.import_panel_open = false;
                                cx.notify();
                            })),
                    ),
            )
            .child(
                v_flex()
                    .p(px(11.0))
                    .rounded(px(R_CARD))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .gap(px(9.0))
                    .child(
                        h_dir()
                            .items_center()
                            .justify_between()
                            .gap(px(8.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(
                                        lucide_svg("hard-drive", 14.0)
                                            .flex_shrink_0()
                                            .text_color(pal.text_secondary),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .truncate()
                                            .child(i18n::tr_zh("通道 1 · 本机客户端一键导入")),
                                    ),
                            )
                            .child(
                                Button::new("ms-todo-rescan")
                                    .outline()
                                    .h(crate::typography::spx(BTN_H_COMPACT)).text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .px(crate::typography::spx(9.0))
                                    .icon(t3k_btn_icon("refresh-cw"))
                                    .label(i18n::tr_zh("重新扫描"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.rescan_ms_todo_dbs(cx);
                                    })),
                            ),
                    )
                    .when(self.detected_ms_dbs.is_empty(), |col| {
                        col.child(
                            div()
                                .w_full()
                                .text_start_dir()
                                .px(px(9.0))
                                .py(px(7.0))
                                .rounded(px(R_CONTROL))
                                .bg(pal.surface_bg)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .text_color(pal.text_secondary)
                                .child(i18n::tr_zh(
                                    "未检测到本机 Microsoft To Do 客户端缓存数据库，请使用下方「通道 2」导入导出文件。",
                                )),
                        )
                    })
                    .children(self.detected_ms_dbs.iter().enumerate().map(|(idx, db)| {
                        let path_clone = db.path.clone();
                        let hint = if db.account_hint.trim().is_empty() {
                            i18n::tr_zh_fmt_str(
                                "本机账号库 #{{index}}",
                                &[("index", &(idx + 1).to_string())],
                            )
                        } else {
                            db.account_hint.clone()
                        };
                        let path_display = ltr_isolate(&db.path.display().to_string());
                        let size_display = ltr_isolate(&format_file_size(db.size_bytes));
                        h_dir()
                            .p(px(9.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .items_center()
                            .justify_between()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .overflow_hidden()
                                    .gap(px(2.0))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .gap(px(7.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_start_dir()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .truncate()
                                                    .child(hint),
                                            )
                                            .child(
                                                div()
                                                    .flex_shrink_0()
                                                    .px(px(6.5))
                                                    .py(px(1.5))
                                                    .rounded(px(4.0))
                                                    .bg(pal.control_track)
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_secondary)
                                                    .child(size_display),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .truncate()
                                            .child(path_display),
                                    ),
                            )
                            .child(
                                Button::new(SharedString::from(format!("ms-db-import-{idx}")))
                                    .primary()
                                    .h(crate::typography::spx(BTN_H_COMPACT)).text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .px(crate::typography::spx(12.0))
                                    .icon(t3k_btn_icon("download"))
                                    .label(i18n::tr_zh("立即导入"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        this.run_import_from_ms_db(path_clone.clone(), cx);
                                    })),
                            )
                    })),
            )
            .child(
                h_dir()
                    .p(px(11.0))
                    .rounded(px(R_CARD))
                    .bg(pal.surface_elevated)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .items_center()
                    .justify_between()
                    .gap(px(12.0))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .items_start_dir()
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .w_full()
                                    .gap(px(7.0))
                                    .items_center()
                                    .child(
                                        lucide_svg("folder-open", 14.0)
                                            .flex_shrink_0()
                                            .text_color(pal.text_secondary),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .truncate()
                                            .child(i18n::tr_zh("通道 2 · 通用导出文件导入")),
                                    ),
                            )
                            .child(
                                div()
                                    .w_full()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .text_color(pal.text_muted)
                                    .child(i18n::tr_zh(
                                        "支持 Microsoft To Do / Graph JSON、CSV、Markdown 清单与 SQLite 数据库文件",
                                    )),
                            ),
                    )
                    .child(if self.browsing_import_file {
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(7.0))
                            .items_center()
                            .px(px(10.0))
                            .h(crate::typography::spx(BTN_H_STANDARD))
                            .rounded(px(R_CONTROL))
                            .bg(pal.control_track)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .child(Spinner::new().color(pal.accent))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(i18n::tr_zh("等待选择文件...")),
                            )
                            .into_any_element()
                    } else {
                        Button::new("todo-browse-import-file")
                            .outline()
                            .h(crate::typography::spx(BTN_H_STANDARD)).text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .px(crate::typography::spx(12.0))
                            .icon(t3k_btn_icon("folder-open"))
                            .label(i18n::tr_zh("选择导出文件"))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.trigger_browse_import_file(cx);
                            }))
                            .into_any_element()
                    }),
            )
            .when_some(self.import_error.clone(), |col, err| {
                col.child(
                    h_dir()
                        .p(px(9.0))
                        .rounded(px(R_CONTROL))
                        .bg(hex_alpha(0xE11D48, if pal.dark { 0x1E } else { 0x0E }))
                        .border_1()
                        .border_color(hex_alpha(0xE11D48, if pal.dark { 0x4E } else { 0x3A }))
                        .gap(px(8.0))
                        .items_center()
                        .child(lucide_svg("circle-alert", 14.5).flex_shrink_0().text_color(pal.danger))
                        .child(
                            div()
                                .flex_1()
                                .min_w_0()
                                .text_start_dir()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.danger)
                                .child(err),
                        ),
                )
            })
            .when_some(self.last_import_summary.clone(), |col, sum| {
                let source = if sum.source_label.trim().is_empty() {
                    "Microsoft To Do".to_string()
                } else {
                    sum.source_label.clone()
                };
                let warning_count = sum.warnings.len();
                let warning_count_s = warning_count.to_string();
                col.child(
                    v_flex()
                        .p(px(10.0))
                        .rounded(px(R_CONTROL))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(hex_alpha(0x16803C, if pal.dark { 0x50 } else { 0x38 }))
                        .gap(px(7.0))
                        .child(
                            h_dir()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .child(
                                    h_dir()
                                        .flex_1()
                                        .min_w_0()
                                        .gap(px(6.0))
                                        .items_center()
                                        .child(
                                            lucide_svg("check", 14.0)
                                                .flex_shrink_0()
                                                .text_color(pal.success),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .truncate()
                                                .child(i18n::tr_zh_fmt(
                                                    "导入完成 · 来源：{{source}}",
                                                    &[("source", source.as_str())],
                                                )),
                                        ),
                                )
                                .when(warning_count > 0, |row| {
                                    row.child(
                                        Button::new("toggle-import-warnings")
                                            .ghost()
                                            .h(crate::typography::spx(BTN_H_COMPACT))
                                            .px(crate::typography::spx(8.0))
                                            .label(if self.import_warnings_expanded {
                                                i18n::tr_zh_fmt(
                                                    "收起 {{count}} 条提示",
                                                    &[("count", warning_count_s.as_str())],
                                                )
                                            } else {
                                                i18n::tr_zh_fmt(
                                                    "查看 {{count}} 条提示",
                                                    &[("count", warning_count_s.as_str())],
                                                )
                                            })
                                            .on_click(cx.listener(|this, _, _, cx| {
                                                this.import_warnings_expanded =
                                                    !this.import_warnings_expanded;
                                                cx.notify();
                                            })),
                                    )
                                }),
                        )
                        .child(
                            h_dir().gap(px(6.0)).flex_wrap().children(
                                [
                                    i18n::tr_zh_fmt(
                                        "新增清单 {{count}}",
                                        &[("count", &sum.lists_imported.to_string())],
                                    ),
                                    i18n::tr_zh_fmt(
                                        "新增任务 {{count}}",
                                        &[("count", &sum.tasks_imported.to_string())],
                                    ),
                                    i18n::tr_zh_fmt(
                                        "同步更新 {{count}}",
                                        &[("count", &sum.tasks_updated.to_string())],
                                    ),
                                    i18n::tr_zh_fmt(
                                        "子步骤 {{count}}",
                                        &[("count", &sum.steps_imported.to_string())],
                                    ),
                                    i18n::tr_zh_fmt(
                                        "附件 {{count}}",
                                        &[("count", &sum.attachments_imported.to_string())],
                                    ),
                                    i18n::tr_zh_fmt(
                                        "跳过重复 {{count}}",
                                        &[("count", &sum.skipped_duplicates.to_string())],
                                    ),
                                ]
                                .into_iter()
                                .map(|stat| {
                                    div()
                                        .px(px(8.0))
                                        .py(px(2.5))
                                        .rounded(px(4.0))
                                        .bg(pal.surface_bg)
                                        .border_1()
                                        .border_color(pal.border_hairline)
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(stat)
                                }),
                            ),
                        )
                        .when(warning_count > 0 && self.import_warnings_expanded, |inner| {
                            inner.child(
                                v_flex()
                                    .max_h(px(120.0))
                                    .overflow_y_scrollbar()
                                    .p(px(8.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_bg)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .gap(px(4.0))
                                    .children(sum.warnings.into_iter().map(|w| {
                                        div()
                                            .w_full()
                                            .min_w_0()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_secondary)
                                            .child(format!("- {w}"))
                                    })),
                            )
                        }),
                )
            });

        animated_page_enter("todo-import-enter", card)
    }

    /// 侧栏精致圆胶囊数字徽标（0 自动隐藏，彻底告别凌乱裸数字与三点杂音）
    fn render_count_pill(count: usize, active: bool, pal: GpuiPalette) -> gpui_kit::AnyElement {
        if count == 0 {
            return div().into_any_element();
        }
        div()
            .flex_shrink_0()
            .min_w(px(20.0))
            .h(px(19.0))
            .px(px(6.5))
            .rounded(px(99.0))
            .flex()
            .items_center()
            .justify_center()
            .bg(if active {
                pal.accent_soft
            } else if pal.dark {
                rgba(0xFFFFFF14).into()
            } else {
                rgba(0x0F172A0E).into()
            })
            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
            .font_weight(FontWeight::SEMIBOLD)
            .text_color(if active {
                pal.accent_text
            } else {
                pal.text_secondary
            })
            .child(count.to_string())
            .into_any_element()
    }

    /// 渲染单条侧栏自定义列表行（统一三道杠图标 + 无三点按钮 + 精致圆胶囊 + 精准右键 + 支持拖拽进/出分组）
    fn render_sidebar_list_item(
        &self,
        list: &TodoList,
        indented: bool,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl();
        let active = self.active_view == list.id && self.search_query.trim().is_empty();
        let lid_open = list.id.clone();
        let lid_ctx = list.id.clone();
        let lname_ctx = list.name.clone();
        let active_cnt = self.store.active_count_for_list(&list.id);
        let list_mode_kanban =
            self.store.get_view_mode(&list.id) == KANBAN_VIEW_MODE_KANBAN;
        let list_theme = ResolvedListTheme::resolve_for_view(&list.id, &list.theme_id, pal);
        let has_custom_theme = !list.theme_id.trim().is_empty() && list.theme_id.trim() != "neutral";
        let icon_color = if has_custom_theme {
            list_theme.dot_color
        } else if active {
            pal.accent_text
        } else {
            pal.accent_text.opacity(0.78)
        };
        let drag_payload = DraggedListPayload {
            list_id: list.id.clone(),
            list_name: list.name.clone(),
        };
        let is_dark = self.dark;
        let start_pad = if indented { 12.0 } else { 9.0 };

        h_dir()
            .id(SharedString::from(format!("clist-{}", list.id)))
            .relative()
            .h(px(32.0))
            .when(!rtl, |d| d.pl(px(start_pad)).pr(px(8.0)))
            .when(rtl, |d| d.pr(px(start_pad)).pl(px(8.0)))
            .rounded(px(R_CONTROL))
            .items_center()
            .justify_between()
            .gap(px(6.0))
            .cursor_pointer()
            .when(active, |el| {
                el.bg(pal.nav_active_bg)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .shadow(pill_shadows(pal.dark))
            })
            .when(!active, |el| {
                el.bg(gpui_kit::transparent_black())
                    .hover(|s| s.bg(pal.wash))
            })
            .on_drag(drag_payload, move |payload, _, _, cx| {
                let label = payload.list_name.clone();
                cx.new(|_| DraggedListPreview {
                    label,
                    dark: is_dark,
                })
            })
            .on_mouse_down(
                MouseButton::Right,
                cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                    cx.stop_propagation();
                    let ax: f32 = ev.position.x.into();
                    let ay: f32 = ev.position.y.into();
                    this.more_menu_delete_confirm = false;
                    this.ctx_menu_group_expanded = false;
                    this.active_popover = ActivePopover::SidebarListMenu {
                        list_id: lid_ctx.clone(),
                        list_name: lname_ctx.clone(),
                        anchor: (ax, ay),
                    };
                    cx.notify();
                }),
            )
            .on_click(cx.listener(move |this, _, window, cx| {
                if this.active_view != lid_open {
                    this.kanban_add_target = None;
                    this.renaming_kanban_status = None;
                }
                this.active_view = lid_open.clone();
                this.completed_visible_limit = COMPLETED_PAGE_STEP;
                this.active_popover = ActivePopover::None;
                this.renaming_list_id = None;
                this.renaming_group_id = None;
                if this.sidebar_drawer_open || this.compact_topmost {
                    this.sidebar_drawer_open = false;
                    this.selected_task_id = None;
                }
                this.release_input_focus(window, cx);
            }))
            .when(active, |row| {
                row.child(
                    div()
                        .absolute()
                        .when(!rtl, |d| d.left(px(0.0)))
                        .when(rtl, |d| d.right(px(0.0)))
                        .top(px(8.0))
                        .h(px(16.0))
                        .w(px(3.0))
                        .rounded(px(99.0))
                        .bg(if has_custom_theme {
                            list_theme.dot_color
                        } else {
                            pal.accent
                        }),
                )
            })
            .child(
                h_dir()
                    .flex_1()
                    .min_w_0()
                    .overflow_hidden()
                    .gap(px(8.0))
                    .items_center()
                    .child(
                        lucide_svg(
                            if list_mode_kanban { "columns-3" } else { "list" },
                            14.5,
                        )
                        .flex_shrink_0()
                        .text_color(icon_color),
                    )
                    .child(
                        truncated_text_with_tooltip(
                            SharedString::from(format!("clist-lbl-{}", list.id)),
                            list.name.clone(),
                            crate::typography::TYPE_BODY,
                            if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            },
                            if active {
                                pal.text_primary
                            } else {
                                pal.text_secondary
                            },
                        )
                        .flex_1(),
                    ),
            )
            .when(active_cnt > 0, |row| {
                row.child(Self::render_count_pill(active_cnt, active, pal))
            })
    }

    fn render_sidebar(
        &self,
        pal: GpuiPalette,
        as_drawer: bool,
        drawer_w: f32,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl();
        let counts = self.store.smart_counts();
        let smart_items: [(&str, SharedString, &str, usize); 8] = [
            (LIST_MY_DAY, i18n::tr_zh("我的一天"), "sun", counts.my_day),
            (LIST_IMPORTANT, i18n::tr_zh("重要"), "star", counts.important),
            (LIST_PLANNED, i18n::tr_zh("已计划"), "calendar", counts.planned),
            (LIST_ASSIGNED, i18n::tr_zh("委派跟进"), "user-check", counts.assigned),
            (LIST_ALL, i18n::tr_zh("全部任务"), "layout-grid", counts.all_active),
            (LIST_GLOBAL_BOARD, i18n::tr_zh("全局看板"), "columns-3", counts.all_active),
            (LIST_TASKS, i18n::tr_zh("收集箱"), "layers", counts.tasks_inbox),
            (LIST_COMPLETED, i18n::tr_zh("已完成"), "square-check", counts.completed),
        ];
        let groups = self.store.database().groups.clone();
        let all_lists = self.store.database().lists.clone();
        let ungrouped_lists: Vec<TodoList> = all_lists
            .iter()
            .filter(|l| {
                l.group_id.trim().is_empty() || !groups.iter().any(|g| g.id == l.group_id)
            })
            .cloned()
            .collect();

        v_flex()
            .w(px(if as_drawer {
                drawer_w
            } else {
                SIDEBAR_WIDTH_DIP
            }))
            .h_full()
            .flex_shrink_0()
            .bg(if as_drawer {
                pal.popover_bg
            } else {
                pal.sidebar_bg
            })
            .when(as_drawer, |d| {
                d.border_end_1()
                    .border_color(pal.overlay_border)
                    .shadow(floating_shadows(pal.dark))
            })
            .px(px(10.0))
            .pt(px(if as_drawer { 8.0 } else { 6.0 }))
            .pb(px(10.0))
            .gap(px(8.0))
            // 覆盖式抽屉顶部对称汉堡收起按钮（1:1 对齐 Microsoft To Do 窄窗/微窗抽屉体验）
            .when(as_drawer, |col| {
                col.child(
                    h_dir()
                        .w_full()
                        .h(px(30.0))
                        .items_center()
                        .justify_between()
                        .gap(px(8.0))
                        .child(
                            h_dir()
                                .flex_1()
                                .min_w_0()
                                .gap(px(8.0))
                                .items_center()
                                .child(
                                    div()
                                        .id("todo-drawer-close-btn")
                                        .size(px(30.0))
                                        .flex_shrink_0()
                                        .rounded(px(R_CONTROL))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .tooltip(|w, cx| {
                                            Tooltip::new(i18n::tr_zh("收起导航抽屉 (Esc)"))
                                                .build(w, cx)
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.sidebar_drawer_open = false;
                                            cx.notify();
                                        }))
                                        .child(
                                            lucide_svg("menu", 16.0)
                                                .text_color(pal.text_primary),
                                        ),
                                )
                                .child(
                                    div()
                                        .flex_1()
                                        .min_w_0()
                                        .text_start_dir()
                                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .truncate()
                                        .child(i18n::tr_zh("清单与分组")),
                                ),
                        ),
                )
            })
            // 搜索框
            .child(
                h_dir()
                    .h(px(30.0))
                    .items_center()
                    .gap(px(6.0))
                    .px(px(9.0))
                    .rounded(px(R_CONTROL))
                    .bg(pal.surface_bg)
                    .border_1()
                    .border_color(pal.border_subtle)
                    .child(lucide_svg("search", 13.5).flex_shrink_0().text_color(pal.text_muted))
                    .child(
                        div().flex_1().min_w_0().child(
                            Input::new(&self.search_input)
                                .appearance(false)
                                .cleanable(true),
                        ),
                    ),
            )
            // 智能视图 + 分组树 + 顶层自定义列表
            .child(
                v_flex()
                    .flex_1()
                    .min_h_0()
                    .gap(px(2.0))
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(|this, _, window, cx| {
                            if this.is_any_text_input_focused(window, cx) {
                                this.release_input_focus(window, cx);
                            }
                        }),
                    )
                    .children(smart_items.into_iter().map(|(id, label, icon_name, count)| {
                        let active =
                            self.active_view == id && self.search_query.trim().is_empty();
                        let id_str = id.to_string();
                        h_dir()
                            .id(SharedString::from(format!("smart-{id}")))
                            .relative()
                            .h(px(32.0))
                            .px(px(9.0))
                            .rounded(px(R_CONTROL))
                            .items_center()
                            .justify_between()
                            .gap(px(6.0))
                            .cursor_pointer()
                            .when(active, |el| {
                                el.bg(pal.nav_active_bg)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .shadow(pill_shadows(pal.dark))
                            })
                            .when(!active, |el| {
                                el.bg(gpui_kit::transparent_black())
                                    .hover(|s| s.bg(pal.wash))
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                if this.active_view != id_str {
                                    this.kanban_add_target = None;
                                    this.renaming_kanban_status = None;
                                }
                                this.active_view = id_str.clone();
                                this.completed_visible_limit = COMPLETED_PAGE_STEP;
                                this.active_popover = ActivePopover::None;
                                this.renaming_list_id = None;
                                this.renaming_group_id = None;
                                this.status_notice = None;
                                if this.sidebar_drawer_open || this.compact_topmost {
                                    this.sidebar_drawer_open = false;
                                    this.selected_task_id = None;
                                }
                                this.release_input_focus(window, cx);
                            }))
                            .when(active, |row| {
                                row.child(
                                    div()
                                        .absolute()
                                        .when(!rtl, |d| d.left(px(0.0)))
                                        .when(rtl, |d| d.right(px(0.0)))
                                        .top(px(8.0))
                                        .h(px(16.0))
                                        .w(px(3.0))
                                        .rounded(px(99.0))
                                        .bg(pal.accent),
                                )
                            })
                            .child(
                                h_dir()
                                    .flex_1()
                                    .gap(px(8.0))
                                    .items_center()
                                    .min_w_0()
                                    .overflow_hidden()
                                    .child(mono_nav_icon(icon_name, active, pal, 14.5))
                                    .child(
                                        truncated_text_with_tooltip(
                                            SharedString::from(format!("smart-lbl-{id}")),
                                            label.to_string(),
                                            crate::typography::TYPE_BODY,
                                            if active {
                                                FontWeight::SEMIBOLD
                                            } else {
                                                FontWeight::MEDIUM
                                            },
                                            if active {
                                                pal.text_primary
                                            } else {
                                                pal.text_secondary
                                            },
                                        )
                                        .flex_1(),
                                    ),
                            )
                            .when(count > 0, |el| {
                                el.child(Self::render_count_pill(count, active, pal))
                            })
                    }))
                    .child(div().my(px(6.0)).child(flat_divider(pal)))
                    // 分组树（支持折叠/展开、原地命名、右键菜单与拖拽落点）
                    .children(groups.into_iter().map(|group| {
                        let gid = group.id.clone();
                        let gid_toggle = group.id.clone();
                        let gid_ctx = group.id.clone();
                        let gname_ctx = group.name.clone();
                        let gid_drop = group.id.clone();
                        let gname_drop = group.name.clone();
                        let gid_empty_drop = group.id.clone();
                        let gname_empty_drop = group.name.clone();
                        let is_renaming =
                            self.renaming_group_id.as_deref() == Some(group.id.as_str());
                        let members: Vec<TodoList> = all_lists
                            .iter()
                            .filter(|l| l.group_id == group.id)
                            .cloned()
                            .collect();
                        let group_active_total: usize = members
                            .iter()
                            .map(|l| self.store.active_count_for_list(&l.id))
                            .sum();
                        let drop_bg = pal.accent_soft;
                        let drop_border = pal.accent;

                        v_flex()
                            .w_full()
                            .gap(px(2.0))
                            .child(
                                h_dir()
                                    .id(SharedString::from(format!("grp-hdr-{gid}")))
                                    .h(px(33.0))
                                    .px(px(9.0))
                                    .rounded(px(R_CONTROL))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(6.0))
                                    .cursor_pointer()
                                    .bg(if pal.dark {
                                        rgba(0xFFFFFF07)
                                    } else {
                                        rgba(0x0F172A05)
                                    })
                                    .border_1()
                                    .border_color(gpui_kit::transparent_black())
                                    .hover(|s| s.bg(pal.wash))
                                    .drag_over::<DraggedListPayload>(move |s, _, _, _| {
                                        s.bg(drop_bg).border_color(drop_border)
                                    })
                                    .on_drop(cx.listener(
                                        move |this, payload: &DraggedListPayload, _, cx| {
                                            match this.store.assign_list_to_group(&payload.list_id, &gid_drop) {
                                                Ok(_) => this.status_notice = Some(i18n::tr_zh_fmt_str(
                                                    "已将「{{list}}」移入分组「{{group}}」",
                                                    &[("list", payload.list_name.as_str()), ("group", gname_drop.as_str())],
                                                )),
                                                Err(e) => this.report_store_error(&e),
                                            }
                                            cx.notify();
                                        },
                                    ))
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(move |this, ev: &MouseDownEvent, _, cx| {
                                            cx.stop_propagation();
                                            let ax: f32 = ev.position.x.into();
                                            let ay: f32 = ev.position.y.into();
                                            this.active_popover =
                                                ActivePopover::SidebarGroupMenu {
                                                    group_id: gid_ctx.clone(),
                                                    group_name: gname_ctx.clone(),
                                                    anchor: (ax, ay),
                                                };
                                            cx.notify();
                                        }),
                                    )
                                    .on_click(cx.listener(move |this, _, window, cx| {
                                        if this.renaming_group_id.as_deref()
                                            != Some(gid_toggle.as_str())
                                        {
                                            if let Err(e) = this.store.toggle_group_collapsed(&gid_toggle) {
                                                this.report_store_error(&e);
                                            }
                                            this.release_input_focus(window, cx);
                                        }
                                    }))
                                    .child(
                                        h_dir()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(7.0))
                                            .items_center()
                                            .child(
                                                lucide_svg("folder", 14.0)
                                                    .flex_shrink_0()
                                                    .text_color(pal.text_secondary),
                                            )
                                            .child(if is_renaming {
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .px(px(5.0))
                                                    .py(px(1.5))
                                                    .rounded(px(4.0))
                                                    .bg(pal.surface_bg)
                                                    .border_1()
                                                    .border_color(pal.accent)
                                                    .on_mouse_down(
                                                        MouseButton::Left,
                                                        |_, _, cx| cx.stop_propagation(),
                                                    )
                                                    .child(
                                                        Input::new(&self.rename_group_input)
                                                            .appearance(false),
                                                    )
                                                    .into_any_element()
                                            } else {
                                                let display_group_name = if group.name == "未命名的组" {
                                                    i18n::tr_zh_str("未命名的组")
                                                } else {
                                                    group.name.clone()
                                                };
                                                truncated_text_with_tooltip(
                                                    SharedString::from(format!("grp-lbl-{gid}")),
                                                    display_group_name,
                                                    crate::typography::TYPE_BODY,
                                                    FontWeight::SEMIBOLD,
                                                    pal.text_primary,
                                                )
                                                .flex_1()
                                                .into_any_element()
                                            }),
                                    )
                                    .child(
                                        h_dir()
                                            .gap(px(5.0))
                                            .items_center()
                                            .flex_shrink_0()
                                            .when(group_active_total > 0, |r| {
                                                r.child(Self::render_count_pill(
                                                    group_active_total,
                                                    false,
                                                    pal,
                                                ))
                                            })
                                            .child(
                                                lucide_svg(
                                                    if group.collapsed {
                                                        "chevron-down"
                                                    } else {
                                                        "chevron-up"
                                                    },
                                                    13.0,
                                                )
                                                .text_color(pal.text_muted),
                                            ),
                                    ),
                            )
                            .when(!group.collapsed, |col| {
                                col.child(
                                    v_flex()
                                        .when(!rtl, |d| d.ml(px(12.0)).pl(px(6.0)))
                                        .when(rtl, |d| d.mr(px(12.0)).pr(px(6.0)))
                                        .border_start_1()
                                        .border_color(pal.border_hairline)
                                        .gap(px(2.0))
                                        .when(members.is_empty(), |empty_col| {
                                            empty_col.child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "grp-empty-{gid_empty_drop}"
                                                    )))
                                                    .w_full()
                                                    .text_start_dir()
                                                    .px(px(10.0))
                                                    .py(px(7.0))
                                                    .rounded(px(R_CONTROL))
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .drag_over::<DraggedListPayload>(
                                                        move |s, _, _, _| {
                                                            s.bg(drop_bg).border_color(drop_border)
                                                        },
                                                    )
                                                    .on_drop(cx.listener(
                                                        move |this, payload: &DraggedListPayload, _, cx| {
                                                            match this.store.assign_list_to_group(&payload.list_id, &gid_empty_drop) {
                                                                Ok(_) => this.status_notice = Some(i18n::tr_zh_fmt_str(
                                                                    "已将「{{list}}」移入分组「{{group}}」",
                                                                    &[("list", payload.list_name.as_str()), ("group", gname_empty_drop.as_str())],
                                                                )),
                                                                Err(e) => this.report_store_error(&e),
                                                            }
                                                            cx.notify();
                                                        },
                                                    ))
                                                    .child(i18n::tr_zh("拖拽列表到此分组")),
                                            )
                                        })
                                        .children(members.iter().map(|list| {
                                            self.render_sidebar_list_item(list, true, pal, cx)
                                        })),
                                )
                            })
                    }))
                    // 顶层未分组列表容器（同时充当「拖出分组回到顶层」的落点区）
                    .child(
                        v_flex()
                            .id("sidebar-ungrouped-dropzone")
                            .w_full()
                            .gap(px(2.0))
                            .rounded(px(R_CONTROL))
                            .drag_over::<DraggedListPayload>({
                                let bg = pal.accent_soft;
                                move |s, _, _, _| s.bg(bg)
                            })
                            .on_drop(cx.listener(
                                |this, payload: &DraggedListPayload, _, cx| {
                                    match this.store.assign_list_to_group(&payload.list_id, "") {
                                        Ok(_) => this.status_notice = Some(i18n::tr_zh_fmt_str(
                                            "已将「{{list}}」移出分组回到顶层",
                                            &[("list", payload.list_name.as_str())],
                                        )),
                                        Err(e) => this.report_store_error(&e),
                                    }
                                    cx.notify();
                                },
                            ))
                            .children(ungrouped_lists.iter().map(|list| {
                                self.render_sidebar_list_item(list, false, pal, cx)
                            })),
                    )
                    .overflow_y_scrollbar(),
            )
            // 底栏：1:1 对齐用户图 7「+ 新建列表」+ 右侧独立「新建组」按钮 + 导入入口
            .child(
                v_flex()
                    .gap(px(6.0))
                    .child(flat_divider(pal))
                    .child(
                        h_dir()
                            .gap(px(5.0))
                            .items_center()
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .h(px(30.0))
                                    .items_center()
                                    .gap(px(6.0))
                                    .px(px(8.0))
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_bg)
                                    .border_1()
                                    .border_color(pal.border_subtle)
                                    .child(
                                        lucide_svg("plus", 14.0)
                                            .flex_shrink_0()
                                            .text_color(pal.text_muted),
                                    )
                                    .child(
                                        div().flex_1().min_w_0().child(
                                            Input::new(&self.new_list_input).appearance(false),
                                        ),
                                    ),
                            )
                            .child(
                                div()
                                    .id("sidebar-new-group-btn")
                                    .size(px(30.0))
                                    .flex_shrink_0()
                                    .rounded(px(R_CONTROL))
                                    .bg(pal.surface_bg)
                                    .border_1()
                                    .border_color(pal.border_subtle)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .tooltip(|w, cx| {
                                        Tooltip::new(i18n::tr_zh("新建组")).build(w, cx)
                                    })
                                    .on_click(cx.listener(|this, _, window, cx| {
                                        match this.store.create_group("") {
                                            Ok(grp) => {
                                                this.status_notice = Some(i18n::tr_zh_str(
                                                    "已新建分组，可直接输入组名",
                                                ));
                                                this.begin_rename_group(&grp.id, window, cx);
                                            }
                                            Err(e) => {
                                                this.report_store_error(&e);
                                                cx.notify();
                                            }
                                        }
                                    }))
                                    .child(
                                        lucide_svg("folder-plus", 14.5)
                                            .text_color(pal.text_secondary),
                                    ),
                            ),
                    )
                    .child(
                        h_dir()
                            .id("sidebar-ms-todo-import")
                            .w_full()
                            .h(crate::typography::spx(BTN_H_COMPACT))
                            .px(crate::typography::spx(9.0))
                            .rounded(px(R_CONTROL))
                            .gap(px(6.0))
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .bg(if self.import_panel_open {
                                pal.control_active
                            } else {
                                pal.surface_bg
                            })
                            .border_1()
                            .border_color(if self.import_panel_open {
                                pal.border_strong
                            } else {
                                pal.border_subtle
                            })
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.open_or_toggle_import_panel(cx);
                            }))
                            .child(
                                lucide_svg("download", 13.0)
                                    .flex_shrink_0()
                                    .text_color(pal.text_secondary),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .truncate()
                                    .child(i18n::tr_zh("从 Microsoft To Do 导入")),
                            ),
                    ),
            )
    }

    /// 扫描单行文本中的 http:// / https:// 链接字节范围（用于强调色与下划线着墨）
    fn find_url_ranges(line: &str) -> Vec<std::ops::Range<usize>> {
        let mut ranges = Vec::new();
        let bytes = line.as_bytes();
        let mut idx = 0usize;
        while idx < bytes.len() {
            let rem = &line[idx..];
            let next_pos = rem
                .find("https://")
                .into_iter()
                .chain(rem.find("http://"))
                .min();
            let Some(rel) = next_pos else {
                break;
            };
            let start = idx + rel;
            let mut end = start;
            for (off, ch) in line[start..].char_indices() {
                if ch.is_whitespace()
                    || matches!(
                        ch,
                        '"' | '\'' | '<' | '>' | '，' | '。' | '；' | '、' | '）' | '】' | '》'
                    )
                {
                    break;
                }
                end = start + off + ch.len_utf8();
            }
            // 剥离 URL 末尾的孤立英文标点
            while end > start {
                let tail = &line[start..end];
                if let Some(last) = tail.chars().next_back() {
                    if matches!(last, '.' | ',' | ';' | ')' | ']' | '!') {
                        end -= last.len_utf8();
                        continue;
                    }
                }
                break;
            }
            if end > start + 8 {
                ranges.push(start..end);
            }
            idx = end.max(start + 7);
        }
        ranges
    }

    /// 多行任务标题原样渲染器（完整保留 SQL / 分点换行，自动识别 URL 高亮着墨）
    fn render_task_title_multiline(
        title: &str,
        completed: bool,
        pal: GpuiPalette,
    ) -> impl IntoElement {
        let normalized = title.replace("\r\n", "\n").replace('\r', "\n");
        let lines: Vec<&str> = normalized.split('\n').collect();
        let total_lines = lines.len();
        let visible_lines = &lines[..total_lines.min(MAX_INLINE_TITLE_LINES)];
        let overflow_lines = total_lines.saturating_sub(MAX_INLINE_TITLE_LINES);

        let link_style = HighlightStyle {
            color: Some(pal.accent_text),
            underline: Some(UnderlineStyle {
                thickness: px(1.0),
                color: Some(pal.accent_text),
                wavy: false,
            }),
            ..Default::default()
        };

        v_flex()
            .w_full()
            .min_w_0()
            .items_start_dir()
            .gap(px(2.0))
            .children(visible_lines.iter().map(|raw_line| {
                let text = if raw_line.is_empty() {
                    " ".to_string()
                } else {
                    (*raw_line).to_string()
                };
                let url_ranges = Self::find_url_ranges(&text);
                let line_node = if url_ranges.is_empty() {
                    StyledText::new(text)
                } else {
                    StyledText::new(text)
                        .with_highlights(url_ranges.into_iter().map(|r| (r, link_style)))
                };
                div()
                    .w_full()
                    .min_w_0()
                    .text_start_dir()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                    .line_height(crate::typography::spx(19.5))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(if completed {
                        pal.text_muted
                    } else {
                        pal.text_primary
                    })
                    .when(completed, |d| d.line_through())
                    .child(line_node)
            }))
            .when(overflow_lines > 0, |col| {
                col.child(
                    div()
                        .w_full()
                        .text_start_dir()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .child(i18n::tr_zh_fmt(
                            "... 还有 {{count}} 行（点击查看完整内容）",
                            &[("count", &overflow_lines.to_string())],
                        )),
                )
            })
    }

    fn render_task_row(
        &self,
        task: &TodoTask,
        show_divider: bool,
        compact_layout: bool,
        list_theme: &ResolvedListTheme,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let rtl = is_rtl();
        let selected = self.selected_task_id.as_deref() == Some(task.id.as_str());
        let tid_select = task.id.clone();
        let tid_ctx = task.id.clone();
        let tid_toggle = task.id.clone();
        let tid_star = task.id.clone();
        let steps_total = task.steps.len();
        let steps_done = task.steps.iter().filter(|s| s.completed).count();
        let attachments_len = task.attachments.len();
        let has_note = !task.note.trim().is_empty();
        let has_recurrence = task.recurrence != RecurrenceRule::None;
        let has_assignee = !task.assignee.trim().is_empty();
        let now = Local::now();
        let (due_label, due_urgency) =
            describe_due_date_i18n(&task.due_date, now.date_naive(), task.completed);
        let rem_info = format_reminder_display_i18n(&task.reminder_at, now);
        let rec_summary = format_recurrence_summary_i18n(
            task.recurrence,
            task.recurrence_interval,
            &task.recurrence_weekdays,
        );

        let show_meta = due_urgency != DueUrgency::None
            || rem_info.is_some()
            || has_assignee
            || steps_total > 0
            || attachments_len > 0
            || has_note
            || !task.tags.is_empty()
            || (task.in_my_day && self.active_view != LIST_MY_DAY)
            || has_recurrence;

        let card_rows = list_theme.card_rows;
        let row_bg = if selected {
            list_theme.task_card_selected
        } else {
            list_theme.task_card_bg
        };
        let row_hover = if selected {
            list_theme.task_card_selected
        } else {
            list_theme.task_card_hover
        };

        let due_color = match due_urgency {
            DueUrgency::Overdue => pal.danger,
            DueUrgency::Today => pal.accent_text,
            DueUrgency::Tomorrow => pal.warning,
            DueUrgency::Upcoming => pal.text_secondary,
            DueUrgency::Archived | DueUrgency::None => pal.text_muted,
        };

        v_flex()
            .w_full()
            .when(card_rows, |c| {
                c.px(px(if compact_layout { 12.0 } else { 18.0 }))
                    .py(px(1.5))
            })
            .child(
                h_dir()
                    .id(SharedString::from(format!("task-{}", task.id)))
                    .relative()
                    .w_full()
                    .min_h(px(40.0))
                    .px(px(if card_rows { 13.0 } else { 18.0 }))
                    .py(px(7.5))
                    .when(card_rows, |r| {
                        r.rounded(px(TASK_CARD_RADIUS))
                            .border_1()
                            .border_color(if selected {
                                list_theme.check_accent
                            } else {
                                list_theme.task_card_border
                            })
                            .shadow(pill_shadows(pal.dark))
                    })
                    .bg(row_bg)
                    .hover(move |s| s.bg(row_hover))
                    .items_start()
                    .gap(px(10.0))
                    .cursor_pointer()
                    .on_mouse_down(
                        MouseButton::Right,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            let ax: f32 = ev.position.x.into();
                            let ay: f32 = ev.position.y.into();
                            this.active_popover = ActivePopover::TaskContextMenu {
                                task_id: tid_ctx.clone(),
                                anchor: (ax, ay),
                                move_sub_open: false,
                            };
                            this.release_input_focus(window, cx);
                        }),
                    )
                    .on_click(cx.listener(move |this, _, window, cx| {
                        this.sidebar_drawer_open = false;
                        this.select_task(&tid_select, window, cx);
                    }))
                    .when(selected && !card_rows, |row| {
                        row.child(
                            div()
                                .absolute()
                                .when(!rtl, |d| d.left(px(0.0)))
                                .when(rtl, |d| d.right(px(0.0)))
                                .top(px(8.0))
                                .bottom(px(8.0))
                                .w(px(3.0))
                                .rounded(px(99.0))
                                .bg(list_theme.check_accent),
                        )
                    })
                    // 圆形勾选框（与首行基线精准对齐，已完成态采用主题同源强调色告别刺眼大绿球）
                    .child(
                        div()
                            .id(SharedString::from(format!("chk-{}", task.id)))
                            .mt(px(1.0))
                            .size(px(18.0))
                            .flex_shrink_0()
                            .rounded(px(99.0))
                            .border_1()
                            .border_color(if task.completed {
                                list_theme.check_accent
                            } else {
                                pal.border_strong
                            })
                            .bg(if task.completed {
                                list_theme.check_accent
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                if let Err(e) = this.store.toggle_completed(&tid_toggle) {
                                    this.report_store_error(&e);
                                }
                                this.release_input_focus(window, cx);
                            }))
                            .when(task.completed, |d| {
                                d.child(lucide_svg("check", 11.0).text_color(pal.on_accent))
                            }),
                    )
                    // 多行完整标题 + 精炼元数据徽标
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .items_start_dir()
                            .gap(px(4.0))
                            .child(Self::render_task_title_multiline(
                                &task.title,
                                task.completed,
                                pal,
                            ))
                            .when(show_meta, |col| {
                                col.child(
                                    h_dir()
                                        .w_full()
                                        .gap(px(8.0))
                                        .flex_wrap()
                                        .items_center()
                                        .when(
                                            task.in_my_day && self.active_view != LIST_MY_DAY,
                                            |row| {
                                                row.child(
                                                    h_dir()
                                                        .gap(px(3.5))
                                                        .items_center()
                                                        .child(
                                                            lucide_svg("sun", 11.0)
                                                                .text_color(pal.warning),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .text_color(pal.text_secondary)
                                                                .child(i18n::tr_zh("我的一天")),
                                                        ),
                                                )
                                            },
                                        )
                                        .when(due_urgency != DueUrgency::None, |row| {
                                            row.child(
                                                h_dir()
                                                    .gap(px(3.5))
                                                    .items_center()
                                                    .child(
                                                        lucide_svg("calendar", 11.0)
                                                            .text_color(due_color),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(match due_urgency {
                                                                DueUrgency::Overdue => {
                                                                    FontWeight::SEMIBOLD
                                                                }
                                                                DueUrgency::Archived => {
                                                                    FontWeight::MEDIUM
                                                                }
                                                                _ => FontWeight::MEDIUM,
                                                            })
                                                            .text_color(due_color)
                                                            .child(due_label.clone()),
                                                    ),
                                            )
                                        })
                                        .when_some(rem_info.clone(), |row, (rem_lbl, rem_ov)| {
                                            let c = if task.completed {
                                                pal.text_muted
                                            } else if rem_ov {
                                                pal.danger
                                            } else {
                                                pal.accent_text
                                            };
                                            row.child(
                                                h_dir()
                                                    .gap(px(3.5))
                                                    .items_center()
                                                    .child(
                                                        lucide_svg("alarm-clock", 11.0)
                                                            .text_color(c),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .text_color(c)
                                                            .child(rem_lbl),
                                                    ),
                                            )
                                        })
                                        .when(has_assignee, |row| {
                                            row.child(
                                                h_dir()
                                                    .px(px(5.5))
                                                    .py(px(1.0))
                                                    .rounded(px(4.0))
                                                    .bg(hex_alpha(
                                                        0x2563EB,
                                                        if pal.dark { 0x22 } else { 0x10 },
                                                    ))
                                                    .gap(px(3.5))
                                                    .items_center()
                                                    .child(
                                                        lucide_svg("user-check", 10.5)
                                                            .text_color(pal.accent_text),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.accent_text)
                                                            .child(task.assignee.clone()),
                                                    ),
                                            )
                                        })
                                        .when(has_recurrence, |row| {
                                            row.child(
                                                h_dir()
                                                    .gap(px(3.5))
                                                    .items_center()
                                                    .child(
                                                        lucide_svg("repeat", 11.0)
                                                            .text_color(pal.text_muted),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .text_color(pal.text_muted)
                                                            .child(rec_summary.clone()),
                                                    ),
                                            )
                                        })
                                        .when(steps_total > 0, |row| {
                                            row.child(
                                                div()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::tr_zh_fmt(
                                                        "步骤 {{done}}/{{total}}",
                                                        &[
                                                            ("done", &steps_done.to_string()),
                                                            ("total", &steps_total.to_string()),
                                                        ],
                                                    )),
                                            )
                                        })
                                        .when(attachments_len > 0, |row| {
                                            row.child(
                                                h_dir()
                                                    .gap(px(3.5))
                                                    .items_center()
                                                    .child(
                                                        lucide_svg("paperclip", 11.0)
                                                            .text_color(pal.text_muted),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh_fmt(
                                                                "附件 {{count}}",
                                                                &[(
                                                                    "count",
                                                                    &attachments_len.to_string(),
                                                                )],
                                                            )),
                                                    ),
                                            )
                                        })
                                        .when(has_note, |row| {
                                            row.child(
                                                h_dir()
                                                    .gap(px(3.0))
                                                    .items_center()
                                                    .child(
                                                        lucide_svg("file-text", 11.0)
                                                            .text_color(pal.text_muted),
                                                    )
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .text_color(pal.text_muted)
                                                            .child(i18n::tr_zh("备注")),
                                                    ),
                                            )
                                        })
                                        .children(task.tags.iter().map(|tag| {
                                            div()
                                                .px(px(6.0))
                                                .py(px(1.0))
                                                .rounded(px(4.0))
                                                .bg(pal.control_track)
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .child(ltr_isolate(&format!("#{tag}")))
                                        })),
                                )
                            }),
                    )
                    // 重要星标（与首行顶对齐）
                    .child(
                        div()
                            .id(SharedString::from(format!("star-{}", task.id)))
                            .mt(px(-1.5))
                            .size(px(24.0))
                            .flex_shrink_0()
                            .rounded(px(R_CONTROL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .bg(if task.important {
                                hex_alpha(0xD97706, if pal.dark { 0x22 } else { 0x12 })
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                cx.stop_propagation();
                            })
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                if let Err(e) = this.store.toggle_important(&tid_star) {
                                    this.report_store_error(&e);
                                }
                                this.release_input_focus(window, cx);
                            }))
                            .child(lucide_svg("star", 14.0).text_color(if task.important {
                                pal.warning
                            } else {
                                pal.text_muted
                            })),
                    ),
            )
            .when(show_divider && !card_rows, |col| {
                col.child(div().px(px(18.0)).child(flat_divider(pal)))
            })
    }
}

impl Render for TodoAppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::theme_bridge::sync_window_rem_size(window);
        let cur_loc = i18n::locale_code();
        if cur_loc != self.last_locale_code {
            self.last_locale_code = cur_loc;
            self.refresh_input_placeholders(window, cx);
        }
        let rtl = is_rtl();

        let live_search = self.search_input.read(cx).value().to_string();
        if live_search != self.search_query {
            self.search_query = live_search;
        }
        let _ = self.drain_async_outcomes(cx);
        if self.detail_sync_dirty {
            self.detail_sync_dirty = false;
            if let Some(sel_id) = self.selected_task_id.clone() {
                if let Some(task) = self.store.get_task(&sel_id).cloned() {
                    // 仅在输入框未处于聚焦编辑态时覆写详情内容，保护用户正在敲入的草稿不被外部热刷新清空
                    if !self.detail_title_input.focus_handle(cx).is_focused(window) {
                        let norm_title = normalize_line_breaks(&task.title);
                        let cur_title = self.detail_title_input.read(cx).value().to_string();
                        if cur_title != norm_title {
                            self.detail_title_input
                                .update(cx, |s, cx| s.set_value(norm_title, window, cx));
                        }
                    }
                    if !self.detail_note_input.focus_handle(cx).is_focused(window) {
                        let norm_note = normalize_line_breaks(&task.note);
                        let cur_note = self.detail_note_input.read(cx).value().to_string();
                        if cur_note != norm_note {
                            self.detail_note_input
                                .update(cx, |s, cx| s.set_value(norm_note, window, cx));
                        }
                    }
                }
            }
        }

        let pal = GpuiPalette::from_tokens(self.dark, &self.accent);
        let (active_tasks, done_tasks) = self.query_visible_tasks();
        let active_len = active_tasks.len();
        let done_len = done_tasks.len();
        let global_counts = self.store.smart_counts();
        let (view_title, view_icon) = self.current_view_meta();
        let vw: f32 = window.viewport_size().width.into();
        let use_drawer_nav = should_use_drawer_nav(self.compact_topmost, vw);
        let selected_task = self
            .selected_task_id
            .as_deref()
            .and_then(|id| self.store.get_task(id).cloned());
        let show_sidebar_drawer = use_drawer_nav && self.sidebar_drawer_open;
        let show_detail_docked = !use_drawer_nav && selected_task.is_some();
        let show_detail_overlay = use_drawer_nav && !show_sidebar_drawer && selected_task.is_some();
        let drawer_w = if vw > 1.0 {
            (vw - 44.0).clamp(220.0, SIDEBAR_DRAWER_WIDTH_DIP)
        } else {
            SIDEBAR_DRAWER_WIDTH_DIP
        };
        let detail_overlay_w = if vw > 1.0 {
            (vw - 24.0).clamp(260.0, DETAIL_PANE_WIDTH_DIP)
        } else {
            DETAIL_PANE_WIDTH_DIP
        };
        let show_bottom_add_bar = self.active_view != LIST_COMPLETED;
        let add_focused = self.new_task_input.focus_handle(cx).is_focused(window);
        let add_has_text = !self.new_task_input.read(cx).value().trim().is_empty();

        let active_theme_id = self
            .preview_theme_override
            .clone()
            .unwrap_or_else(|| self.store.get_view_theme(&self.active_view));
        let list_theme =
            ResolvedListTheme::resolve_for_view(&self.active_view, &active_theme_id, pal);
        let (cur_sort, cur_sort_asc) = self.store.get_view_sort(&self.active_view);
        let is_renaming_here = self.renaming_list_id.as_deref() == Some(self.active_view.as_str());
        let immersive = list_theme.immersive_canvas;
        let card_rows = list_theme.card_rows;
        let effective_show_completed = self.show_completed || self.active_view == LIST_COMPLETED;
        let active_view_for_sort = self.active_view.clone();
        let active_view_for_clear_sort = self.active_view.clone();
        let can_rename_header =
            self.is_active_view_custom_list() && self.search_query.trim().is_empty();
        let is_global_board = self.active_view == LIST_GLOBAL_BOARD;
        let search_active = !self.search_query.trim().is_empty();
        let view_mode_is_kanban =
            self.store.get_view_mode(&self.active_view) == KANBAN_VIEW_MODE_KANBAN;
        let show_kanban = !search_active
            && (is_global_board || (self.is_active_view_custom_list() && view_mode_is_kanban));
        let kanban_board_id = self.active_view.clone();
        let kanban_target_label: Option<String> = if show_kanban {
            self.kanban_add_target.as_ref().and_then(|sid| {
                let board = if is_global_board {
                    LIST_GLOBAL_BOARD
                } else {
                    self.active_view.as_str()
                };
                self.store
                    .board_statuses(board)
                    .into_iter()
                    .find(|s| &s.id == sid)
                    .map(|s| i18n::tr_zh_str(&s.name))
            })
        } else {
            None
        };

        // 主任务纸面容器（Fluent 2 精确 8px 四角对称 GPU 圆角裁切画布，RTL 下左右对称镜像）
        let (canvas_tl_r, canvas_tr_r, canvas_bl_r, canvas_br_r) =
            resolve_canvas_corner_radii_for_dir(use_drawer_nav, show_detail_docked, rtl);
        let main_surface = div()
            .relative()
            .flex_1()
            .h_full()
            .min_w_0()
            .min_h_0()
            .when(!use_drawer_nav, |el| {
                el.rounded_tl(px(canvas_tl_r))
                    .rounded_tr(px(canvas_tr_r))
                    .rounded_bl(px(canvas_bl_r))
                    .rounded_br(px(canvas_br_r))
                    .when(!immersive, |d| {
                        d.border_start_1()
                            .border_t_1()
                            .border_b_1()
                            .when(show_detail_docked, |d2| d2.border_end_1())
                            .border_color(pal.border_hairline)
                    })
            })
            .overflow_hidden()
            .child(render_list_theme_backdrop(
                &list_theme,
                self.dark,
                canvas_tl_r,
                canvas_tr_r,
                canvas_bl_r,
                canvas_br_r,
            ))
            .child(
                v_flex()
                    .relative()
                    .size_full()
                    // 列表页头（在置顶微窗或窄窗模式起始端展示 ≡ 汉堡导航按钮，点击滑出完整清单抽屉）
                    .child(
                        v_flex()
                            .w_full()
                            .flex_shrink_0()
                            .when(use_drawer_nav, |hdr| {
                                hdr.child(
                                    h_dir()
                                        .w_full()
                                        .px(px(12.0))
                                        .pt(px(8.0))
                                        .pb(px(0.0))
                                        .items_center()
                                        .justify_between()
                                        .child(
                                            div()
                                                .id("todo-drawer-open-btn")
                                                .size(px(30.0))
                                                .rounded(px(R_CONTROL))
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .cursor_pointer()
                                                .hover({
                                                    let hb = list_theme.header_btn_hover;
                                                    move |s| s.bg(hb)
                                                })
                                                .tooltip(|w, cx| {
                                                    Tooltip::new(i18n::tr_zh(
                                                        "打开导航菜单，切换清单与分组",
                                                    ))
                                                    .build(w, cx)
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.active_popover = ActivePopover::None;
                                                    this.sidebar_drawer_open =
                                                        !this.sidebar_drawer_open;
                                                    cx.notify();
                                                }))
                                                .child(
                                                    lucide_svg("menu", 16.5)
                                                        .text_color(list_theme.header_text),
                                                ),
                                        ),
                                )
                            })
                            .child(
                                h_dir()
                                    .w_full()
                                    .px(px(if use_drawer_nav { 14.0 } else { 20.0 }))
                                    .pt(px(if use_drawer_nav { 4.0 } else { 15.0 }))
                                    .pb(px(10.0))
                                    .items_center()
                                    .justify_between()
                                    .gap(px(10.0))
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .items_start_dir()
                                            .gap(px(3.0))
                                            .child(if is_renaming_here {
                                                h_dir()
                                                    .w_full()
                                                    .gap(px(6.0))
                                                    .items_center()
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .px(px(8.0))
                                                            .py(px(3.0))
                                                            .rounded(px(R_CONTROL))
                                                            .bg(pal.surface_bg)
                                                            .border_1()
                                                            .border_color(pal.accent)
                                                            .child(
                                                                Input::new(&self.rename_list_input)
                                                                    .appearance(false),
                                                            ),
                                                    )
                                                    .child(
                                                        Button::new("rename-save-btn")
                                                            .primary()
                                                            .h(crate::typography::spx(BTN_H_COMPACT)).text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                            .px(crate::typography::spx(9.0))
                                                            .label(i18n::tr_zh("保存"))
                                                            .on_click(cx.listener(|this, _, _, cx| {
                                                                let v = this
                                                                    .rename_list_input
                                                                    .read(cx)
                                                                    .value()
                                                                    .to_string();
                                                                this.commit_rename_list(&v, cx);
                                                            })),
                                                    )
                                                    .into_any_element()
                                            } else {
                                                h_dir()
                                                    .id("todo-list-title-btn")
                                                    .w_full()
                                                    .min_w_0()
                                                    .gap(px(8.0))
                                                    .items_center()
                                                    .when(can_rename_header, |el| {
                                                        el.cursor_pointer()
                                                            .tooltip(|w, cx| {
                                                                Tooltip::new(i18n::tr_zh(
                                                                    "点击重命名此清单",
                                                                ))
                                                                .build(w, cx)
                                                            })
                                                            .on_click(cx.listener(
                                                                |this, _, window, cx| {
                                                                    this.begin_rename_active_list(
                                                                        window, cx,
                                                                    );
                                                                },
                                                            ))
                                                    })
                                                    .child(
                                                        lucide_svg(
                                                            view_icon,
                                                            if self.compact_topmost { 16.0 } else { 18.0 },
                                                        )
                                                        .flex_shrink_0()
                                                        .text_color(list_theme.header_text),
                                                    )
                                                    .child(
                                                        div()
                                                            .flex_1()
                                                            .min_w_0()
                                                            .text_start_dir()
                                                            .text_size(crate::typography::fpx(if self.compact_topmost {
                                                                16.5
                                                            } else {
                                                                20.0
                                                            }))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(list_theme.header_text)
                                                            .truncate()
                                                            .child(view_title.clone()),
                                                    )
                                                    .into_any_element()
                                            })
                                            .child({
                                                let active_s = active_len.to_string();
                                                let done_s = done_len.to_string();
                                                let today_s = ltr_isolate(&today_iso_date());
                                                div()
                                                    .w_full()
                                                    .text_start_dir()
                                                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                    .text_color(list_theme.header_subtext)
                                                    .truncate()
                                                    .child(if self.compact_topmost {
                                                        i18n::tr_zh_fmt(
                                                            "进行中 {{active}} · 已完成 {{done}}",
                                                            &[
                                                                ("active", active_s.as_str()),
                                                                ("done", done_s.as_str()),
                                                            ],
                                                        )
                                                    } else {
                                                        i18n::tr_zh_fmt(
                                                            "{{date}} · 进行中 {{active}} 项 · 已完成 {{done}} 项",
                                                            &[
                                                                ("date", today_s.as_str()),
                                                                ("active", active_s.as_str()),
                                                                ("done", done_s.as_str()),
                                                            ],
                                                        )
                                                    })
                                            }),
                                    )
                                    // 末端动作集群：保持在顶部 (Alt+向上) + ... 更多菜单（含排序/主题/打印/邮件/固定/删除）
                                    .child(
                                        h_dir()
                                            .gap(px(6.0))
                                            .flex_shrink_0()
                                            .items_center()
                                            // 0. 项目看板：列表视图 / 看板视图切换胶囊
                                            .when(
                                                !is_global_board
                                                    && !search_active
                                                    && self.is_active_view_custom_list(),
                                                |row| {
                                                    row.child(self.render_kanban_view_toggle(
                                                        &list_theme,
                                                        pal,
                                                        cx,
                                                    ))
                                                },
                                            )
                                            // 1. 保持在顶部 (Alt+向上)
                                            .child(
                                                h_dir()
                                                    .id("todo-keep-on-top-btn")
                                                    .h(px(30.0))
                                                    .px(px(8.0))
                                                    .rounded(px(R_CONTROL))
                                                    .bg(if self.compact_topmost {
                                                        pal.accent
                                                    } else {
                                                        list_theme.header_btn_bg
                                                    })
                                                    .border_1()
                                                    .border_color(if self.compact_topmost {
                                                        pal.accent
                                                    } else {
                                                        list_theme.header_btn_border
                                                    })
                                                    .items_center()
                                                    .justify_center()
                                                    .gap(px(5.0))
                                                    .cursor_pointer()
                                                    .hover({
                                                        let hb = list_theme.header_btn_hover;
                                                        let acc = pal.accent;
                                                        let cmp = self.compact_topmost;
                                                        move |s| s.bg(if cmp { acc } else { hb })
                                                    })
                                                    .tooltip({
                                                        let tip = if self.compact_topmost {
                                                            i18n::tr_zh(
                                                                "退出置顶微窗并恢复原窗 (Alt+向上)",
                                                            )
                                                        } else {
                                                            i18n::tr_zh("保持在顶部 (Alt+向上)")
                                                        };
                                                        move |w, cx| {
                                                            Tooltip::new(tip.clone()).build(w, cx)
                                                        }
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.toggle_compact_topmost(cx);
                                                    }))
                                                    .child(
                                                        lucide_svg("picture-in-picture-2", 14.5)
                                                            .flex_shrink_0()
                                                            .text_color(if self.compact_topmost {
                                                                pal.on_accent
                                                            } else {
                                                                list_theme.header_text
                                                            }),
                                                    )
                                                    .when(self.compact_topmost, |b| {
                                                        b.child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.on_accent)
                                                                .whitespace_nowrap()
                                                                .child(i18n::tr_zh("还原")),
                                                        )
                                                    }),
                                            )
                                            // 2. `...` 列表更多菜单
                                            .child(
                                                div()
                                                    .id("todo-list-more-btn")
                                                    .size(px(30.0))
                                                    .rounded(px(R_CONTROL))
                                                    .bg(if matches!(
                                                        self.active_popover,
                                                        ActivePopover::ListMoreMenu
                                                    ) {
                                                        list_theme.header_btn_hover
                                                    } else {
                                                        list_theme.header_btn_bg
                                                    })
                                                    .border_1()
                                                    .border_color(list_theme.header_btn_border)
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .hover({
                                                        let hb = list_theme.header_btn_hover;
                                                        move |s| s.bg(hb)
                                                    })
                                                    .tooltip(|w, cx| {
                                                        Tooltip::new(i18n::tr_zh(
                                                            "列表选项：重命名、排序、主题、打印与快捷方式",
                                                        ))
                                                        .build(w, cx)
                                                    })
                                                    .on_click(cx.listener(|this, _, _, cx| {
                                                        this.toggle_popover(
                                                            ActivePopover::ListMoreMenu,
                                                            cx,
                                                        );
                                                    }))
                                                    .child(
                                                        lucide_svg("ellipsis", 16.0)
                                                            .text_color(list_theme.header_text),
                                                    ),
                                            ),
                                    ),
                            )
                            // 活跃排序指示条（当非默认排序时常驻页头下方，一键反转升降序或清除）
                            .when(cur_sort != TodoSortBy::Default, |hdr| {
                                let sort_lbl = localized_sort_label(cur_sort);
                                hdr.child(
                                    h_dir()
                                        .px(px(if self.compact_topmost { 14.0 } else { 20.0 }))
                                        .pb(px(8.0))
                                        .child(
                                            h_dir()
                                                .px(px(9.0))
                                                .py(px(3.5))
                                                .rounded(px(99.0))
                                                .bg(if immersive {
                                                    rgba(0x00000042).into()
                                                } else {
                                                    pal.surface_elevated
                                                })
                                                .border_1()
                                                .border_color(if immersive {
                                                    rgba(0xFFFFFF36).into()
                                                } else {
                                                    pal.border_hairline
                                                })
                                                .gap(px(6.0))
                                                .items_center()
                                                .child(
                                                    h_dir()
                                                        .id("sort-pill-flip")
                                                        .gap(px(5.0))
                                                        .items_center()
                                                        .cursor_pointer()
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            if let Err(e) = this.store.set_view_sort(
                                                                &active_view_for_sort,
                                                                cur_sort,
                                                                !cur_sort_asc,
                                                            ) {
                                                                this.report_store_error(&e);
                                                            }
                                                            cx.notify();
                                                        }))
                                                        .child(
                                                            lucide_svg(
                                                                if cur_sort_asc {
                                                                    "arrow-up"
                                                                } else {
                                                                    "arrow-down"
                                                                },
                                                                12.0,
                                                            )
                                                            .flex_shrink_0()
                                                            .text_color(list_theme.header_text),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(list_theme.header_text)
                                                                .child(i18n::tr_zh_fmt(
                                                                    "按{{sort}}排序",
                                                                    &[("sort", sort_lbl.as_ref())],
                                                                )),
                                                        ),
                                                )
                                                .child(
                                                    div()
                                                        .id("sort-pill-clear")
                                                        .size(px(16.0))
                                                        .rounded(px(99.0))
                                                        .flex()
                                                        .items_center()
                                                        .justify_center()
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(rgba(0xFFFFFF2A)))
                                                        .on_click(cx.listener(move |this, _, _, cx| {
                                                            if let Err(e) = this.store.set_view_sort(
                                                                &active_view_for_clear_sort,
                                                                TodoSortBy::Default,
                                                                false,
                                                            ) {
                                                                this.report_store_error(&e);
                                                            }
                                                            cx.notify();
                                                        }))
                                                        .child(
                                                            lucide_svg("x", 11.0)
                                                                .text_color(list_theme.header_subtext),
                                                        ),
                                                ),
                                        ),
                                )
                            })
                            .when(!immersive, |hdr| {
                                hdr.child(flat_divider(pal))
                            }),
                    )
                    // Microsoft To Do 导入内嵌面板
                    .when(self.import_panel_open, |col| {
                        col.child(self.render_import_panel(pal, cx))
                    })
                    // 任务列表滚动区 / 看板列视图（点击空白区域自动释放输入框焦点回根容器，保障快捷键立即可用）
                    .child(
                        if show_kanban {
                            self.render_kanban_board(
                                &kanban_board_id,
                                &list_theme,
                                use_drawer_nav,
                                pal,
                                cx,
                            )
                        } else {
                        v_flex()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .w_full()
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, _, window, cx| {
                                    if this.is_any_text_input_focused(window, cx) {
                                        this.release_input_focus(window, cx);
                                    }
                                }),
                            )
                            .when(card_rows, |c| {
                                c.pt(px(2.0))
                                    .pb(px(if show_bottom_add_bar { 8.0 } else { 14.0 }))
                            })
                            .when(active_len == 0 && done_len == 0, |col| {
                                col.child(
                                    v_flex()
                                        .flex_1()
                                        .items_center()
                                        .justify_center()
                                        .px(px(16.0))
                                        .py(px(44.0))
                                        .gap(px(10.0))
                                        .child(
                                            div()
                                                .size(px(42.0))
                                                .rounded(px(R_CARD))
                                                .bg(if immersive {
                                                    rgba(0x00000030).into()
                                                } else {
                                                    pal.surface_elevated
                                                })
                                                .border_1()
                                                .border_color(if immersive {
                                                    rgba(0xFFFFFF33).into()
                                                } else {
                                                    pal.border_hairline
                                                })
                                                .flex()
                                                .items_center()
                                                .justify_center()
                                                .child(
                                                    lucide_svg("square-check", 19.0)
                                                        .text_color(list_theme.header_text),
                                                ),
                                        )
                                        .child(
                                            div()
                                                .text_center()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_SUBHEAD))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(list_theme.header_text)
                                                .child(i18n::tr_zh("当前清单一片清净")),
                                        )
                                        .child(
                                            div()
                                                .text_center()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .text_color(list_theme.header_subtext)
                                                .child(if show_bottom_add_bar {
                                                    i18n::tr_zh(
                                                        "在下方输入任务按 Enter 秒创建，Shift+Enter 换行，支持 #标签",
                                                    )
                                                } else {
                                                    i18n::tr_zh("已完成的待办将汇总归档在此")
                                                }),
                                        ),
                                )
                            })
                            .children(active_tasks.iter().enumerate().map(|(idx, t)| {
                                let show_div = idx + 1 < active_len;
                                self.render_task_row(
                                    t,
                                    show_div,
                                    use_drawer_nav,
                                    &list_theme,
                                    pal,
                                    cx,
                                )
                            }))
                            .when(done_len > 0, |col| {
                                let visible_done_count =
                                    done_len.min(self.completed_visible_limit);
                                let remaining_done = done_len.saturating_sub(visible_done_count);
                                col.child(
                                    h_dir()
                                        .id("toggle-done-sec")
                                        .w_full()
                                        .px(px(if use_drawer_nav { 12.0 } else { 18.0 }))
                                        .pt(px(12.0))
                                        .pb(px(6.0))
                                        .items_center()
                                        .child(
                                            h_dir()
                                                .id("toggle-done-pill")
                                                .gap(px(6.0))
                                                .px(px(11.0))
                                                .py(px(4.5))
                                                .rounded(px(TASK_CARD_RADIUS))
                                                .cursor_pointer()
                                                .bg(if immersive {
                                                    rgba(0x00000038)
                                                } else if pal.dark {
                                                    rgba(0xFFFFFF12)
                                                } else {
                                                    rgba(0x0F172A0B)
                                                })
                                                .border_1()
                                                .border_color(if immersive {
                                                    rgba(0xFFFFFF26).into()
                                                } else {
                                                    pal.border_hairline
                                                })
                                                .hover(|s| {
                                                    s.bg(if immersive {
                                                        rgba(0x0000004E).into()
                                                    } else {
                                                        pal.wash_strong
                                                    })
                                                })
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    if this.active_view != LIST_COMPLETED {
                                                        this.show_completed = !this.show_completed;
                                                        cx.notify();
                                                    }
                                                }))
                                                .items_center()
                                                .child(
                                                    lucide_svg(
                                                        if effective_show_completed {
                                                            "chevron-down"
                                                        } else {
                                                            icon_chevron_forward()
                                                        },
                                                        13.0,
                                                    )
                                                    .flex_shrink_0()
                                                    .text_color(list_theme.header_text),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(list_theme.header_text)
                                                        .child(i18n::tr_zh("已完成")),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(list_theme.header_subtext)
                                                        .child(done_len.to_string()),
                                                ),
                                        ),
                                )
                                .when(effective_show_completed, |c2| {
                                    c2.children(
                                        done_tasks
                                            .iter()
                                            .take(visible_done_count)
                                            .enumerate()
                                            .map(|(idx, t)| {
                                                let show_div = idx + 1 < visible_done_count;
                                                self.render_task_row(
                                                    t,
                                                    show_div,
                                                    use_drawer_nav,
                                                    &list_theme,
                                                    pal,
                                                    cx,
                                                )
                                            }),
                                    )
                                    .when(remaining_done > 0, |c3| {
                                        let next_batch = remaining_done.min(COMPLETED_PAGE_STEP);
                                        let next_s = next_batch.to_string();
                                        let rem_s = remaining_done.to_string();
                                        c3.child(
                                            h_dir()
                                                .w_full()
                                                .flex_wrap()
                                                .px(px(if use_drawer_nav {
                                                    12.0
                                                } else {
                                                    18.0
                                                }))
                                                .pt(px(8.0))
                                                .pb(px(12.0))
                                                .gap(px(8.0))
                                                .items_center()
                                                .justify_center()
                                                .child(
                                                    div()
                                                        .id("todo-load-more-done")
                                                        .px(px(12.0))
                                                        .py(px(5.0))
                                                        .rounded(px(99.0))
                                                        .cursor_pointer()
                                                        .bg(if immersive {
                                                            rgba(0x00000038).into()
                                                        } else {
                                                            pal.surface_bg
                                                        })
                                                        .border_1()
                                                        .border_color(if immersive {
                                                            rgba(0xFFFFFF2E).into()
                                                        } else {
                                                            pal.border_subtle
                                                        })
                                                        .hover(|s| {
                                                            s.bg(if immersive {
                                                                rgba(0x00000050).into()
                                                            } else {
                                                                pal.wash_strong
                                                            })
                                                        })
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(list_theme.header_text)
                                                        .on_click(cx.listener(|this, _, _, cx| {
                                                            this.completed_visible_limit = this
                                                                .completed_visible_limit
                                                                .saturating_add(COMPLETED_PAGE_STEP);
                                                            cx.notify();
                                                        }))
                                                        .child(i18n::tr_zh_fmt(
                                                            "再加载 {{next}} 条（剩余 {{remaining}} 条）",
                                                            &[
                                                                ("next", next_s.as_str()),
                                                                ("remaining", rem_s.as_str()),
                                                            ],
                                                        )),
                                                )
                                                .child(
                                                    div()
                                                        .id("todo-show-all-done")
                                                        .px(px(10.0))
                                                        .py(px(5.0))
                                                        .rounded(px(99.0))
                                                        .cursor_pointer()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(list_theme.header_subtext)
                                                        .hover(|s| s.bg(rgba(0x00000024)))
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                this.completed_visible_limit =
                                                                    done_len;
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(i18n::tr_zh("展开全部")),
                                                ),
                                        )
                                    })
                                })
                            })
                            .overflow_y_scrollbar()
                            .into_any_element()
                        }
                    )
                    // 底部固定停靠「+ 添加任务」悬浮微霜卡（长列表随时可达，统一 5px Fluent 2 精工圆角）
                    .when(show_bottom_add_bar, |col| {
                        let add_bg = if immersive {
                            if add_focused || add_has_text {
                                if pal.dark {
                                    rgba(0x232938FF).into()
                                } else {
                                    gpui_kit::rgb(0xFFFFFF).into()
                                }
                            } else if pal.dark {
                                rgba(0x1B202CEB).into()
                            } else {
                                rgba(0xFFFFFFEA).into()
                            }
                        } else {
                            list_theme.task_card_bg
                        };
                        let add_hover_bg = if immersive {
                            if pal.dark {
                                rgba(0x232938FA).into()
                            } else {
                                rgba(0xFFFFFFFA).into()
                            }
                        } else {
                            list_theme.task_card_hover
                        };
                        let add_border = if add_focused {
                            list_theme.check_accent
                        } else {
                            list_theme.task_card_border
                        };
                        col.child(
                            div()
                                .w_full()
                                .flex_shrink_0()
                                .px(px(if use_drawer_nav { 12.0 } else { 18.0 }))
                                .pt(px(6.0))
                                .pb(px(if self.compact_topmost { 12.0 } else { 14.0 }))
                                .child(
                                    h_dir()
                                        .w_full()
                                        .px(px(13.0))
                                        .py(px(7.0))
                                        .gap(px(9.0))
                                        .items_start()
                                        .rounded(px(TASK_CARD_RADIUS))
                                        .bg(add_bg)
                                        .border_1()
                                        .border_color(add_border)
                                        .shadow(pill_shadows(pal.dark))
                                        .hover(move |s| s.bg(add_hover_bg))
                                        .child(
                                            div()
                                                .mt(px(4.0))
                                                .flex_shrink_0()
                                                .child(
                                                    lucide_svg("plus", 16.0).text_color(
                                                        if add_focused || add_has_text {
                                                            list_theme.check_accent
                                                        } else {
                                                            pal.text_secondary
                                                        },
                                                    ),
                                                ),
                                        )
                                        .when_some(
                                            kanban_target_label.clone(),
                                            |row, status_label| {
                                                let st_hex = self
                                                    .kanban_add_target
                                                    .as_ref()
                                                    .and_then(|sid| {
                                                        let board = if is_global_board {
                                                            LIST_GLOBAL_BOARD
                                                        } else {
                                                            self.active_view.as_str()
                                                        };
                                                        self.store
                                                            .board_statuses(board)
                                                            .into_iter()
                                                            .find(|s| &s.id == sid)
                                                            .map(|s| s.color)
                                                    })
                                                    .unwrap_or_default();
                                                let chip_color = kanban::status_color_hex(&st_hex);
                                                row.child(
                                                    h_dir()
                                                        .id("kanban-add-target-chip")
                                                        .flex_shrink_0()
                                                        .mt(px(1.5))
                                                        .gap(px(4.0))
                                                        .px(px(7.0))
                                                        .py(px(2.5))
                                                        .rounded(px(99.0))
                                                        .bg(hex_alpha(
                                                            chip_color,
                                                            if pal.dark { 0x26 } else { 0x14 },
                                                        ))
                                                        .border_1()
                                                        .border_color(hex_alpha(
                                                            chip_color,
                                                            if pal.dark { 0x55 } else { 0x3D },
                                                        ))
                                                        .items_center()
                                                        .child(
                                                            lucide_svg("columns-3", 10.5)
                                                                .text_color(hex_alpha(
                                                                    chip_color,
                                                                    0xFF,
                                                                )),
                                                        )
                                                        .child(
                                                            div()
                                                                .text_size(crate::typography::fpx(
                                                                    crate::typography::TYPE_CAPTION,
                                                                ))
                                                                .font_weight(FontWeight::MEDIUM)
                                                                .text_color(pal.text_primary)
                                                                .whitespace_nowrap()
                                                                .child(status_label),
                                                        )
                                                        .child(
                                                            div()
                                                                .id("kanban-add-target-clear")
                                                                .size(px(14.0))
                                                                .rounded(px(99.0))
                                                                .flex()
                                                                .items_center()
                                                                .justify_center()
                                                                .cursor_pointer()
                                                                .hover(|s| s.bg(pal.wash_strong))
                                                                .on_mouse_down(
                                                                    MouseButton::Left,
                                                                    |_, _, cx| {
                                                                        cx.stop_propagation()
                                                                    },
                                                                )
                                                                .on_click(cx.listener(
                                                                    |this, _, _, cx| {
                                                                        cx.stop_propagation();
                                                                        this.kanban_add_target =
                                                                            None;
                                                                        cx.notify();
                                                                    },
                                                                ))
                                                                .child(
                                                                    lucide_svg("x", 10.0)
                                                                        .text_color(
                                                                            pal.text_secondary,
                                                                        ),
                                                                ),
                                                        ),
                                                )
                                            },
                                        )
                                        .child(
                                            div().flex_1().min_w_0().child(
                                                Textarea::new(&self.new_task_input)
                                                    .appearance(false),
                                            ),
                                        )
                                        .when(!use_drawer_nav || add_has_text, |row| {
                                            let btn = Button::new("todo-quick-add")
                                                .h(crate::typography::spx(BTN_H_COMPACT)).text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .px(crate::typography::spx(10.0))
                                                .label(i18n::tr_zh("添加"))
                                                .on_click(cx.listener(|this, _, window, cx| {
                                                    let raw = this
                                                        .new_task_input
                                                        .read(cx)
                                                        .value()
                                                        .replace("\r\n", "\n")
                                                        .replace('\r', "\n");
                                                    let trimmed = raw.trim().to_string();
                                                    if trimmed.is_empty() {
                                                        this.status_notice = Some(i18n::tr_zh_str(
                                                            "请先输入任务标题",
                                                        ));
                                                        this.new_task_input.update(cx, |s, cx| {
                                                            s.focus(window, cx);
                                                        });
                                                        cx.notify();
                                                    } else {
                                                        if this.add_new_task(&trimmed) {
                                                            this.new_task_input.update(cx, |s, cx| {
                                                                s.set_value("", window, cx);
                                                            });
                                                        }
                                                        cx.notify();
                                                    }
                                                }));
                                            row.child(if add_has_text {
                                                btn.primary()
                                            } else {
                                                btn.outline()
                                            })
                                        }),
                                ),
                        )
                    }),
            );

        let active_popover_layer = self.render_active_popover(window, pal, cx);
        let status_summary_text = if let Some(msg) = &self.status_notice {
            msg.clone()
        } else {
            let active_s = global_counts.all_active.to_string();
            let assigned_s = global_counts.assigned.to_string();
            let done_s = global_counts.completed.to_string();
            i18n::tr_zh_fmt_str(
                "WAL 本地已同步 · 待办 {{active}} 项 · 委派 {{assigned}} 项 · 已完成 {{done}} 项",
                &[
                    ("active", active_s.as_str()),
                    ("assigned", assigned_s.as_str()),
                    ("done", done_s.as_str()),
                ],
            )
        };

        div()
            .relative()
            .size_full()
            .track_focus(&self.root_focus)
            .bg(pal.window_bg)
            .text_color(pal.text_primary)
            .on_drop(cx.listener(|this, paths: &ExternalPaths, _, cx| {
                if let Some(tid) = this.selected_task_id.clone() {
                    this.attach_dropped_paths(&tid, paths.paths(), cx);
                }
            }))
            .child(
                v_flex()
                    .size_full()
                    // 1. 36px 无缝顶栏
                    .child(
                        TitleBar::new().child(
                            h_dir()
                                .w_full()
                                .items_center()
                                .justify_between()
                                .gap(px(8.0))
                                .pr(px(8.0))
                                .child(
                                    h_dir()
                                        .min_w_0()
                                        .gap(px(8.0))
                                        .items_center()
                                        .child(tools3000_brand_logo(17.0))
                                        .child(
                                            div()
                                                .min_w_0()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                                .font_weight(FontWeight::SEMIBOLD)
                                                .text_color(pal.text_primary)
                                                .truncate()
                                                .child(if self.compact_topmost {
                                                    i18n::tr_zh("To Do · 置顶")
                                                } else {
                                                    SharedString::from("Tools3000 To Do")
                                                }),
                                        ),
                                )
                                .child(
                                    h_dir()
                                        .flex_shrink_0()
                                        .gap(px(6.0))
                                        .items_center()
                                        .when(!use_drawer_nav, |row| {
                                            row.child(
                                                titlebar_clickable(
                                                    h_dir()
                                                        .id("todo-top-import")
                                                        .h(crate::typography::spx(BTN_H_COMPACT))
                                                        .px(crate::typography::spx(9.0))
                                                        .rounded(px(R_CONTROL))
                                                        .gap(px(5.0))
                                                        .items_center()
                                                        .cursor_pointer()
                                                        .bg(if self.import_panel_open {
                                                            pal.control_active
                                                        } else {
                                                            gpui_kit::transparent_black()
                                                        })
                                                        .border_1()
                                                        .border_color(if self.import_panel_open {
                                                            pal.border_strong
                                                        } else {
                                                            gpui_kit::transparent_black()
                                                        })
                                                        .hover(|s| s.bg(pal.wash_strong)),
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    this.open_or_toggle_import_panel(cx);
                                                }))
                                                .child(
                                                    lucide_svg("download", 13.5)
                                                        .flex_shrink_0()
                                                        .text_color(pal.text_secondary),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_primary)
                                                        .whitespace_nowrap()
                                                        .child(i18n::tr_zh("导入待办")),
                                                ),
                                            )
                                            .child(
                                                titlebar_clickable(
                                                    h_dir()
                                                        .id("todo-top-export-md")
                                                        .h(crate::typography::spx(BTN_H_COMPACT))
                                                        .px(crate::typography::spx(9.0))
                                                        .rounded(px(R_CONTROL))
                                                        .gap(px(5.0))
                                                        .items_center()
                                                        .cursor_pointer()
                                                        .hover(|s| s.bg(pal.wash_strong)),
                                                )
                                                .on_click(cx.listener(|this, _, _, cx| {
                                                    let md =
                                                        export_to_markdown(this.store.database());
                                                    let path = TodoStore::default_data_dir().join(
                                                        format!(
                                                            "todo_export_{}.md",
                                                            today_iso_date()
                                                        ),
                                                    );
                                                    if std::fs::write(&path, md).is_ok() {
                                                        let p = path.display().to_string();
                                                        this.status_notice =
                                                            Some(i18n::tr_zh_fmt_str(
                                                                "已导出全库至 {{path}}",
                                                                &[("path", p.as_str())],
                                                            ));
                                                    }
                                                    cx.notify();
                                                }))
                                                .child(
                                                    lucide_svg("upload", 13.5)
                                                        .flex_shrink_0()
                                                        .text_color(pal.text_secondary),
                                                )
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.text_primary)
                                                        .whitespace_nowrap()
                                                        .child(i18n::tr_zh("备份")),
                                                ),
                                            )
                                        })
                                        .child(
                                            titlebar_clickable(
                                                div()
                                                    .id("todo-toggle-theme")
                                                    .size(px(BTN_H_COMPACT))
                                                    .rounded(px(R_CONTROL))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(pal.wash_strong)),
                                            )
                                            .tooltip(|w, cx| {
                                                Tooltip::new(i18n::tr_zh("切换深色/浅色主题"))
                                                    .build(w, cx)
                                            })
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.set_appearance(
                                                    !this.dark,
                                                    this.accent.clone(),
                                                    window,
                                                    cx,
                                                );
                                            }))
                                            .child(
                                                lucide_svg(
                                                    if self.dark { "sun" } else { "moon" },
                                                    14.0,
                                                )
                                                .text_color(pal.text_secondary),
                                            ),
                                        ),
                                ),
                        ),
                    )
                    // 2. 主体三栏区（RTL 下对称镜像为 [详情抽屉 | 主任务画布 | 列表侧栏]；窄窗/微窗自动切换覆盖抽屉）
                    .child(
                        div()
                            .relative()
                            .flex_1()
                            .min_h_0()
                            .w_full()
                            .overflow_hidden()
                            .child(
                                h_dir()
                                    .size_full()
                                    .items_stretch()
                                    .overflow_hidden()
                                    .when(!use_drawer_nav, |row| {
                                        row.child(self.render_sidebar(
                                            pal,
                                            false,
                                            SIDEBAR_WIDTH_DIP,
                                            cx,
                                        ))
                                    })
                                    .child(
                                        h_dir()
                                            .flex_1()
                                            .h_full()
                                            .min_w_0()
                                            .min_h_0()
                                            .items_stretch()
                                            .child(main_surface)
                                            .when_some(
                                                if show_detail_docked {
                                                    selected_task.clone()
                                                } else {
                                                    None
                                                },
                                                |row, task| {
                                                    row.child(self.render_detail_pane(
                                                        &task,
                                                        DETAIL_PANE_WIDTH_DIP,
                                                        pal,
                                                        cx,
                                                    ))
                                                },
                                            ),
                                    ),
                            )
                            // 缩小/置顶微窗覆盖式导航抽屉（LTR 靠左、RTL 靠右滑出）
                            .when(show_sidebar_drawer, |body| {
                                body.child(
                                    div()
                                        .id("todo-sidebar-drawer-backdrop")
                                        .absolute()
                                        .inset_0()
                                        .bg(rgba(0x00000072))
                                        .flex()
                                        .when(rtl, |d| d.justify_end())
                                        .occlude()
                                        .on_mouse_down(
                                            MouseButton::Left,
                                            cx.listener(|this, _, _, cx| {
                                                this.sidebar_drawer_open = false;
                                                cx.notify();
                                            }),
                                        )
                                        .child(
                                            div()
                                                .id("todo-sidebar-drawer-surface")
                                                .h_full()
                                                .w(px(drawer_w))
                                                .occlude()
                                                .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                    cx.stop_propagation();
                                                })
                                                .child(self.render_sidebar(pal, true, drawer_w, cx)),
                                        ),
                                )
                            })
                            // 缩小/置顶微窗覆盖式任务详情抽屉（LTR 靠右、RTL 靠左滑出）
                            .when_some(
                                if show_detail_overlay {
                                    selected_task
                                } else {
                                    None
                                },
                                |body, task| {
                                    body.child(
                                        div()
                                            .id("todo-detail-overlay-backdrop")
                                            .absolute()
                                            .inset_0()
                                            .bg(rgba(0x00000066))
                                            .flex()
                                            .when(!rtl, |d| d.justify_end())
                                            .occlude()
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(|this, _, _, cx| {
                                                    this.selected_task_id = None;
                                                    cx.notify();
                                                }),
                                            )
                                            .child(
                                                div()
                                                    .id("todo-detail-overlay-surface")
                                                    .h_full()
                                                    .w(px(detail_overlay_w))
                                                    .shadow(floating_shadows(pal.dark))
                                                    .occlude()
                                                    .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                                        cx.stop_propagation();
                                                    })
                                                    .child(self.render_detail_pane(
                                                        &task,
                                                        detail_overlay_w,
                                                        pal,
                                                        cx,
                                                    )),
                                            ),
                                    )
                                },
                            ),
                    )
                    // 3. 底部状态栏（置顶微窗隐藏以节省垂直空间；窄窗自动收起末端快捷键胶囊防挤压）
                    .when(!self.compact_topmost, |col| {
                        col.child(
                            desktop_status_bar(pal)
                                .flex_row_dir()
                                .child(
                                    h_dir()
                                        .flex_1()
                                        .gap(px(6.0))
                                        .items_center()
                                        .min_w_0()
                                        .overflow_hidden()
                                        .child(
                                            div()
                                                .flex_shrink_0()
                                                .size(px(6.0))
                                                .rounded(px(99.0))
                                                .bg(pal.success),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .text_start_dir()
                                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                                .font_weight(FontWeight::MEDIUM)
                                                .text_color(pal.text_secondary)
                                                .truncate()
                                                .child(status_summary_text),
                                        ),
                                )
                                .when(!use_drawer_nav, |bar| {
                                    bar.child(
                                        h_dir()
                                            .flex_shrink_0()
                                            .gap(px(8.0))
                                            .items_center()
                                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                            .text_color(pal.text_muted)
                                            .child(
                                                h_dir()
                                                    .gap(px(4.0))
                                                    .items_center()
                                                    .child(kbd_cap_compact("Enter", pal))
                                                    .child(i18n::tr_zh("创建")),
                                            )
                                            .child(
                                                h_dir()
                                                    .gap(px(4.0))
                                                    .items_center()
                                                    .child(kbd_combo_compact("Shift+Enter", pal))
                                                    .child(i18n::tr_zh("换行")),
                                            )
                                            .child(div().w(px(1.0)).h(px(10.0)).bg(pal.divider))
                                            .child(i18n::tr_zh("右键更多操作"))
                                            .child(div().w(px(1.0)).h(px(10.0)).bg(pal.divider))
                                            .child(
                                                h_dir()
                                                    .gap(px(4.0))
                                                    .items_center()
                                                    .child(kbd_combo_compact("Alt+↑", pal))
                                                    .child(i18n::tr_zh("置顶")),
                                            ),
                                    )
                                }),
                        )
                    }),
            )
            // 悬浮弹出层（提醒/迷你日历/重复/跟进人/移动清单/...菜单/侧栏右键菜单 — 始终高于抽屉层）
            .when_some(active_popover_layer, |root, overlay| root.child(overlay))
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn normalize_view_id_handles_all_smart_views_and_custom_lists() {
        assert_eq!(TodoAppView::normalize_view_id(None), LIST_MY_DAY);
        assert_eq!(TodoAppView::normalize_view_id(Some("assigned")), LIST_ASSIGNED);
        assert_eq!(TodoAppView::normalize_view_id(Some("delegated")), LIST_ASSIGNED);
        assert_eq!(TodoAppView::normalize_view_id(Some("list_abc")), "list_abc");
        assert_eq!(
            TodoAppView::normalize_view_id(Some("global_board")),
            LIST_GLOBAL_BOARD
        );
        assert_eq!(
            TodoAppView::normalize_view_id(Some("kanban")),
            LIST_GLOBAL_BOARD
        );
    }

    #[test]
    fn find_url_ranges_extracts_clean_http_and_https_links_in_chinese_text() {
        let line = "reddit.com 结尾加选项可以显示中文，比如 https://www.reddit.com/r/ObsidianMD/comments/tfjf8k/show_microsoft_to_do_tasks/?tl=zh-hans";
        let ranges = TodoAppView::find_url_ranges(line);
        assert_eq!(ranges.len(), 1);
        assert_eq!(
            &line[ranges[0].clone()],
            "https://www.reddit.com/r/ObsidianMD/comments/tfjf8k/show_microsoft_to_do_tasks/?tl=zh-hans"
        );

        let mixed = "查看文档(http://127.0.0.1:8080/docs)，以及 https://example.com/a?b=1。";
        let ranges2 = TodoAppView::find_url_ranges(mixed);
        assert_eq!(ranges2.len(), 2);
        assert_eq!(&mixed[ranges2[0].clone()], "http://127.0.0.1:8080/docs");
        assert_eq!(&mixed[ranges2[1].clone()], "https://example.com/a?b=1");
    }

    #[test]
    fn drawer_nav_and_canvas_corner_radii_stay_symmetrical() {
        assert!(!should_use_drawer_nav(false, 1120.0));
        assert!(should_use_drawer_nav(false, 620.0));
        assert!(should_use_drawer_nav(true, 1120.0));
        assert!(should_use_drawer_nav(true, 368.0));

        // 宽屏无详情：LTR 左上与左下对称 8px 圆角；RTL 右上与右下对称 8px 圆角
        assert_eq!(resolve_canvas_corner_radii(false, false), (8.0, 0.0, 8.0, 0.0));
        assert_eq!(
            resolve_canvas_corner_radii_for_dir(false, false, true),
            (0.0, 8.0, 0.0, 8.0)
        );
        // 宽屏开详情：四角完整对称 8px 圆角
        assert_eq!(resolve_canvas_corner_radii(false, true), (8.0, 8.0, 8.0, 8.0));
        assert_eq!(
            resolve_canvas_corner_radii_for_dir(false, true, true),
            (8.0, 8.0, 8.0, 8.0)
        );
        // 微窗/窄窗抽屉态：全幅零碎角贴合 Win11 硬件圆角
        assert_eq!(resolve_canvas_corner_radii(true, false), (0.0, 0.0, 0.0, 0.0));
        assert_eq!(resolve_canvas_corner_radii(true, true), (0.0, 0.0, 0.0, 0.0));
        assert_eq!(
            resolve_canvas_corner_radii_for_dir(true, false, true),
            (0.0, 0.0, 0.0, 0.0)
        );
    }
}
