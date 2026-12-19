// ─────────────────────────────────────────────────────────────────────────────
// todo/kanban_window.rs — Tools3000 独立宽屏看板工作台 (Tools3000 Kanban)
//
// 设计原则：
//   - 与「待办清单 (Tools3000 To Do)」彻底拆分为两个独立原生窗口，共用底层 TodoStore WAL 实时联动；
//   - 顶栏清爽隔离「全局看板」与各自定义清单的「项目看板」，支持看板内实时搜索、按项目筛选与新建项目；
//   - 多列横向流转：跨列拖拽、列头快捷新建、列折叠、重命名、7 色标识改色、左右排序、列类型切换与删列迁移；
//   - 右侧看板专属任务详情抽屉：支持直接切换「项目状态」与「全局状态」、所属项目、截止日期、跟进人、子步骤与备注。
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::HashMap;
use std::time::Duration;

use chrono::Local;
use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, Textarea, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{v_flex, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AppContext as _, Context, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, ParentElement as _, Render,
    SharedString, StatefulInteractiveElement as _, Styled as _, Subscription, Window,
};
use tools3000_todo_engine::{
    offset_iso_date, resolve_effective_status_id, today_iso_date, DueUrgency, KanbanStatus,
    KanbanStatusKind, QuickAddParams, TodoStore, TodoTask, LIST_ALL, LIST_GLOBAL_BOARD, LIST_TASKS,
};

use crate::assets_icons::lucide_svg;
use crate::host_router::{push_host_command, HostUiCommand};
use crate::i18n::{self, h_dir, icon_chevron_forward, RtlStyledExt};
use crate::ipc_errors::friendly_backend_error;
use crate::theme_bridge::{apply_gpui_theme, hex_alpha, GpuiPalette, SurfaceMaterial};
use crate::ui_primitives::{
    desktop_status_bar, flat_divider, floating_shadows, kbd_cap_compact, kbd_combo_compact,
    pill_shadows, titlebar_clickable, tools3000_brand_logo, truncated_text_with_tooltip,
    BTN_H_COMPACT, R_CARD, R_CONTROL,
};
use crate::window_shell::is_own_window_visible_and_unminimized;

use super::detail_pane::describe_due_date_i18n;

pub const KANBAN_WINDOW_TITLE: &str = "Tools3000 Kanban";
const KANBAN_COLUMN_WIDTH_DIP: f32 = 296.0;
const KANBAN_COLLAPSED_WIDTH_DIP: f32 = 52.0;
const KANBAN_DETAIL_WIDTH_DIP: f32 = 340.0;
const EXTERNAL_SYNC_POLL_INTERVAL_MS: u64 = 1200;

const KANBAN_STATUS_PALETTE: &[&str] = &[
    "blue", "violet", "amber", "teal", "rose", "green", "slate",
];

#[derive(Debug, Clone)]
struct DraggedTaskPayload {
    task_id: String,
    title: String,
}

struct DraggedTaskPreview {
    title: String,
    dark: bool,
    accent: String,
}

impl Render for DraggedTaskPreview {
    fn render(&mut self, _window: &mut Window, _cx: &mut Context<Self>) -> impl IntoElement {
        let pal = GpuiPalette::from_tokens(self.dark, &self.accent);
        let first_line = self
            .title
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .lines()
            .next()
            .unwrap_or(&self.title)
            .trim()
            .to_string();
        h_dir()
            .w(px(236.0))
            .px(px(10.0))
            .py(px(7.0))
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
            .shadow(pill_shadows(self.dark))
            .child(lucide_svg("square-check", 13.0).text_color(pal.accent_text))
            .child(
                div()
                    .flex_1()
                    .min_w_0()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_primary)
                    .truncate()
                    .child(first_line),
            )
    }
}

pub fn status_color_hex(color: &str) -> u32 {
    match color.trim().to_ascii_lowercase().as_str() {
        "blue" => 0x2563EB,
        "violet" | "purple" => 0x7C3AED,
        "amber" | "orange" => 0xD97706,
        "teal" => 0x0D9488,
        "rose" | "red" => 0xE11D48,
        "green" | "emerald" => 0x16A34A,
        "slate" => 0x64748B,
        _ => 0x2563EB,
    }
}

fn kanban_status_palette_color(index: usize) -> &'static str {
    KANBAN_STATUS_PALETTE[index % KANBAN_STATUS_PALETTE.len()]
}

#[derive(Debug, Clone, PartialEq)]
enum KanbanPopover {
    None,
    ColumnMenu {
        board_id: String,
        status_id: String,
        anchor: (f32, f32),
        confirm_delete: bool,
    },
}

pub struct KanbanAppView {
    store: TodoStore,
    dark: bool,
    accent: String,
    surface_material: SurfaceMaterial,
    last_locale_code: String,

    /// 当前激活看板：LIST_GLOBAL_BOARD（全局看板）或自定义清单 ID（项目看板）
    active_board: String,
    /// 全局看板按项目筛选：None 表示全部项目，Some(list_id) 仅看指定清单
    global_project_filter: Option<String>,
    /// 看板内实时搜索关键词
    search_query: String,
    /// 当前选中任务（在右侧展开详情抽屉）
    selected_task_id: Option<String>,
    /// 详情抽屉是否需同步输入框内容
    detail_sync_dirty: bool,
    /// 详情抽屉二次确认删除
    detail_delete_confirm: bool,
    /// 看板列头「+」指定的目标新建列 ID
    add_target_status_id: Option<String>,
    /// 状态列原地重命名草稿 (board_id, status_id)
    renaming_status: Option<(String, String)>,
    /// 浮层菜单
    popover: KanbanPopover,
    /// 状态栏反馈文案
    status_notice: Option<String>,

    root_focus: FocusHandle,
    search_input: Entity<InputState>,
    new_board_input: Entity<InputState>,
    new_task_input: Entity<TextareaState>,
    rename_status_input: Entity<InputState>,
    detail_title_input: Entity<TextareaState>,
    detail_note_input: Entity<TextareaState>,
    detail_assignee_input: Entity<InputState>,
    detail_step_input: Entity<InputState>,
    _subscriptions: Vec<Subscription>,
}

impl Focusable for KanbanAppView {
    fn focus_handle(&self, _cx: &gpui_kit::App) -> FocusHandle {
        self.root_focus.clone()
    }
}

impl KanbanAppView {
    pub fn new(
        initial_board: Option<String>,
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

        let active_board = Self::normalize_board_id(&store, initial_board.as_deref());
        let selected_task_id = initial_task_id
            .as_deref()
            .map(str::trim)
            .filter(|s| !s.is_empty() && store.get_task(s).is_some())
            .map(|s| s.to_string());

        let root_focus = cx.focus_handle();
        let search_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh("在当前看板中搜索任务..."))
        });
        let new_board_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh("新建项目看板..."))
        });
        let new_task_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(i18n::tr_zh("添加任务到看板（Enter 创建，Shift+Enter 换行）"))
                .soft_wrap(true)
                .auto_grow(1, 5)
        });
        let rename_status_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh("输入状态列名称，回车保存..."))
        });
        let detail_title_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(i18n::tr_zh("任务标题（支持换行与多行代码片段）"))
                .soft_wrap(true)
                .auto_grow(1, 6)
        });
        let detail_note_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(i18n::tr_zh("记录灵感、链接或执行细节..."))
                .soft_wrap(true)
                .auto_grow(3, 12)
        });
        let detail_assignee_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh("输入姓名或角色，回车确认..."))
        });
        let detail_step_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh("添加步骤，回车确认..."))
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
            &new_board_input,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    let name = state.read(cx).value().trim().to_string();
                    if !name.is_empty() {
                        match this.store.create_list(&name, "blue", "list") {
                            Ok(list) => {
                                this.active_board = list.id;
                                this.global_project_filter = None;
                                this.add_target_status_id = None;
                                this.popover = KanbanPopover::None;
                                this.status_notice = Some(i18n::tr_zh_fmt_str(
                                    "已新建项目看板「{{name}}」",
                                    &[("name", name.as_str())],
                                ));
                                state.update(cx, |s, cx| s.set_value("", window, cx));
                                this.notify_peer_todo_window();
                            }
                            Err(e) => this.report_store_error(&e),
                        }
                        cx.notify();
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
                    this.commit_rename_status(&name, cx);
                    if matches!(ev, InputEvent::PressEnter { .. }) {
                        this.release_input_focus(window, cx);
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
                                } else {
                                    this.notify_peer_todo_window();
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
                            } else {
                                this.notify_peer_todo_window();
                            }
                            cx.notify();
                        }
                    }
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &detail_assignee_input,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    let name = state.read(cx).value().trim().to_string();
                    if let Some(tid) = this.selected_task_id.clone() {
                        let unchanged = this
                            .store
                            .get_task(&tid)
                            .map(|t| t.assignee.trim() == name)
                            .unwrap_or(true);
                        if !unchanged {
                            match this.store.set_task_assignee(&tid, &name) {
                                Ok(_) => {
                                    this.notify_peer_todo_window();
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
                            cx.notify();
                        }
                    }
                    if matches!(ev, InputEvent::PressEnter { .. }) {
                        this.release_input_focus(window, cx);
                    }
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &detail_step_input,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    let title = state.read(cx).value().trim().to_string();
                    if !title.is_empty() {
                        if let Some(tid) = this.selected_task_id.clone() {
                            match this.store.add_step(&tid, &title) {
                                Ok(_) => {
                                    state.update(cx, |s, cx| s.set_value("", window, cx));
                                    this.notify_peer_todo_window();
                                }
                                Err(e) => this.report_store_error(&e),
                            }
                        }
                        cx.notify();
                    }
                }
            },
        ));

        let win_handle = window.window_handle();
        let weak_self = cx.entity().downgrade();
        subs.push(cx.intercept_keystrokes(move |ev, window, cx| {
            if window.window_handle() != win_handle {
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
                } else if key == "escape" && !mods.control && !mods.alt {
                    if !matches!(view.popover, KanbanPopover::None) {
                        view.popover = KanbanPopover::None;
                        view.release_input_focus(window, cx);
                        handled = true;
                    } else if view.renaming_status.is_some() {
                        view.renaming_status = None;
                        view.release_input_focus(window, cx);
                        handled = true;
                    } else if view.is_any_text_input_focused(window, cx) {
                        view.release_input_focus(window, cx);
                        handled = true;
                    } else if view.selected_task_id.is_some() {
                        view.selected_task_id = None;
                        view.detail_delete_confirm = false;
                        cx.notify();
                        handled = true;
                    }
                }
            });
            if handled {
                cx.stop_propagation();
            }
        }));

        // 后台 WAL 监听：与独立待办窗口及 CLI 修改保持毫秒级同步
        cx.spawn(async move |this, cx| loop {
            cx.background_executor()
                .timer(Duration::from_millis(EXTERNAL_SYNC_POLL_INTERVAL_MS))
                .await;
            if !is_own_window_visible_and_unminimized(KANBAN_WINDOW_TITLE) {
                continue;
            }
            let alive = this
                .update(cx, |view, cx| {
                    if view.store.sync_from_disk_if_changed() {
                        view.reconcile_after_store_reload(cx);
                    }
                })
                .is_ok();
            if !alive {
                break;
            }
        })
        .detach();

        let detail_sync_dirty = selected_task_id.is_some();
        Self {
            store,
            dark,
            accent,
            surface_material: crate::theme_bridge::current_surface_material(),
            last_locale_code: i18n::current_locale_code().to_string(),
            active_board,
            global_project_filter: None,
            search_query: String::new(),
            selected_task_id,
            detail_sync_dirty,
            detail_delete_confirm: false,
            add_target_status_id: None,
            renaming_status: None,
            popover: KanbanPopover::None,
            status_notice: None,
            root_focus,
            search_input,
            new_board_input,
            new_task_input,
            rename_status_input,
            detail_title_input,
            detail_note_input,
            detail_assignee_input,
            detail_step_input,
            _subscriptions: subs,
        }
    }

    fn normalize_board_id(store: &TodoStore, raw: Option<&str>) -> String {
        let trimmed = raw.unwrap_or("").trim();
        if trimmed.is_empty()
            || trimmed.eq_ignore_ascii_case(LIST_GLOBAL_BOARD)
            || trimmed.eq_ignore_ascii_case("global_kanban")
            || trimmed.eq_ignore_ascii_case("kanban")
            || trimmed.eq_ignore_ascii_case("all")
        {
            return LIST_GLOBAL_BOARD.to_string();
        }
        if store.database().lists.iter().any(|l| l.id == trimmed) {
            trimmed.to_string()
        } else {
            LIST_GLOBAL_BOARD.to_string()
        }
    }

    fn notify_peer_todo_window(&self) {
        push_host_command(HostUiCommand::ReloadTodo);
    }

    fn release_input_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.root_focus, cx);
        cx.notify();
    }

    fn is_any_text_input_focused(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.search_input.focus_handle(cx).is_focused(window)
            || self.new_board_input.focus_handle(cx).is_focused(window)
            || self.new_task_input.focus_handle(cx).is_focused(window)
            || self.rename_status_input.focus_handle(cx).is_focused(window)
            || self.detail_title_input.focus_handle(cx).is_focused(window)
            || self.detail_note_input.focus_handle(cx).is_focused(window)
            || self.detail_assignee_input.focus_handle(cx).is_focused(window)
            || self.detail_step_input.focus_handle(cx).is_focused(window)
    }

    fn refresh_input_placeholders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_input.update(cx, |s, cx| {
            s.set_placeholder(i18n::tr_zh("在当前看板中搜索任务..."), window, cx);
        });
        self.new_board_input.update(cx, |s, cx| {
            s.set_placeholder(i18n::tr_zh("新建项目看板..."), window, cx);
        });
        self.new_task_input.update(cx, |s, cx| {
            s.set_placeholder(
                i18n::tr_zh("添加任务到看板（Enter 创建，Shift+Enter 换行）"),
                window,
                cx,
            );
        });
        self.rename_status_input.update(cx, |s, cx| {
            s.set_placeholder(i18n::tr_zh("输入状态列名称，回车保存..."), window, cx);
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
        self.detail_assignee_input.update(cx, |s, cx| {
            s.set_placeholder(i18n::tr_zh("输入姓名或角色，回车确认..."), window, cx);
        });
        self.detail_step_input.update(cx, |s, cx| {
            s.set_placeholder(i18n::tr_zh("添加步骤，回车确认..."), window, cx);
        });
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
        push_host_command(HostUiCommand::SetAppearance {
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
        material: SurfaceMaterial,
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

    fn report_store_error(&mut self, err: &str) {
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
                self.detail_delete_confirm = false;
            } else {
                self.detail_sync_dirty = true;
            }
        }
        if self.active_board != LIST_GLOBAL_BOARD
            && !self
                .store
                .database()
                .lists
                .iter()
                .any(|l| l.id == self.active_board)
        {
            self.active_board = LIST_GLOBAL_BOARD.to_string();
            self.add_target_status_id = None;
        }
        if let Some(filter_id) = self.global_project_filter.as_deref() {
            if filter_id != LIST_TASKS
                && !self
                    .store
                    .database()
                    .lists
                    .iter()
                    .any(|l| l.id == filter_id)
            {
                self.global_project_filter = None;
            }
        }
        if let Some((board_id, _)) = self.renaming_status.clone() {
            if board_id != LIST_GLOBAL_BOARD
                && !self
                    .store
                    .database()
                    .lists
                    .iter()
                    .any(|l| l.id == board_id)
            {
                self.renaming_status = None;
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

    pub fn switch_board(
        &mut self,
        board_id: Option<String>,
        task_id: Option<String>,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        self.reload_store(cx);
        if let Some(raw) = board_id {
            let trimmed = raw.trim();
            if !trimmed.is_empty() {
                let next = Self::normalize_board_id(&self.store, Some(trimmed));
                if next != self.active_board {
                    self.active_board = next;
                    self.add_target_status_id = None;
                    self.renaming_status = None;
                    self.popover = KanbanPopover::None;
                }
            }
        }
        if let Some(tid) = task_id {
            let trimmed = tid.trim();
            if !trimmed.is_empty() && self.store.get_task(trimmed).is_some() {
                self.select_task(trimmed, window, cx);
                return;
            }
        }
        cx.notify();
    }

    fn select_task(&mut self, task_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        self.selected_task_id = Some(task_id.to_string());
        self.detail_delete_confirm = false;
        self.popover = KanbanPopover::None;
        self.sync_detail_inputs(task_id, window, cx);
        cx.notify();
    }

    fn sync_detail_inputs(&mut self, task_id: &str, window: &mut Window, cx: &mut Context<Self>) {
        let Some(task) = self.store.get_task(task_id).cloned() else {
            return;
        };
        self.detail_sync_dirty = false;
        self.detail_title_input.update(cx, |s, cx| {
            if s.value() != task.title {
                s.set_value(task.title.clone(), window, cx);
            }
        });
        self.detail_note_input.update(cx, |s, cx| {
            if s.value() != task.note {
                s.set_value(task.note.clone(), window, cx);
            }
        });
        self.detail_assignee_input.update(cx, |s, cx| {
            if s.value() != task.assignee {
                s.set_value(task.assignee.clone(), window, cx);
            }
        });
    }

    fn resolve_list_display_name(&self, list_id: &str) -> String {
        if list_id == LIST_TASKS || list_id.trim().is_empty() {
            return i18n::tr_zh_str("收集箱");
        }
        self.store
            .database()
            .lists
            .iter()
            .find(|l| l.id == list_id)
            .map(|l| l.name.clone())
            .unwrap_or_else(|| i18n::tr_zh_str("收集箱"))
    }

    fn add_new_task(&mut self, raw: &str) -> bool {
        let normalized_title = raw.replace("\r\n", "\n").replace('\r', "\n");
        let list_id = if self.active_board == LIST_GLOBAL_BOARD {
            self.global_project_filter
                .clone()
                .unwrap_or_else(|| LIST_TASKS.to_string())
        } else {
            self.active_board.clone()
        };
        let params = QuickAddParams {
            title: normalized_title,
            list_id,
            in_my_day: false,
            important: false,
            due_date: String::new(),
            note: String::new(),
            attached_path: String::new(),
            source_app: "Tools3000 Kanban".to_string(),
        };
        match self.store.add_task(params) {
            Ok(task) => {
                if let Some(target_status) = self.add_target_status_id.take() {
                    if let Err(e) = self.store.set_task_board_status(
                        &task.id,
                        &self.active_board,
                        &target_status,
                    ) {
                        self.report_store_error(&e);
                    }
                }
                let summary = task.title.lines().next().unwrap_or(&task.title);
                self.status_notice = Some(i18n::tr_zh_fmt_str(
                    "已创建任务「{{title}}」",
                    &[("title", summary)],
                ));
                self.notify_peer_todo_window();
                true
            }
            Err(e) => {
                self.report_store_error(&e);
                false
            }
        }
    }

    fn apply_kanban_drop(
        &mut self,
        task_id: &str,
        board_id: &str,
        status_id: &str,
        cx: &mut Context<Self>,
    ) {
        match self
            .store
            .set_task_board_status(task_id, board_id, status_id)
        {
            Ok(Some(updated)) => {
                let status_name = self
                    .store
                    .board_statuses(board_id)
                    .into_iter()
                    .find(|s| s.id == status_id)
                    .map(|s| i18n::tr_zh_str(&s.name))
                    .unwrap_or_default();
                let summary = updated
                    .title
                    .lines()
                    .next()
                    .unwrap_or(&updated.title)
                    .to_string();
                self.status_notice = Some(i18n::tr_zh_fmt_str(
                    "已将「{{title}}」移至「{{status}}」",
                    &[("title", summary.as_str()), ("status", status_name.as_str())],
                ));
                self.popover = KanbanPopover::None;
                self.notify_peer_todo_window();
            }
            Ok(None) => {}
            Err(e) => self.report_store_error(&e),
        }
        cx.notify();
    }

    fn begin_rename_status(
        &mut self,
        board_id: &str,
        status_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cur_name = self
            .store
            .board_statuses(board_id)
            .into_iter()
            .find(|s| s.id == status_id)
            .map(|s| s.name)
            .unwrap_or_default();
        self.popover = KanbanPopover::None;
        self.renaming_status = Some((board_id.to_string(), status_id.to_string()));
        self.rename_status_input.update(cx, |s, cx| {
            s.set_value(cur_name, window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    fn commit_rename_status(&mut self, new_name: &str, cx: &mut Context<Self>) {
        let Some((board_id, status_id)) = self.renaming_status.take() else {
            return;
        };
        let clean = new_name.trim();
        if !clean.is_empty() {
            if let Err(e) = self
                .store
                .rename_kanban_status(&board_id, &status_id, clean)
            {
                self.report_store_error(&e);
            } else {
                self.notify_peer_todo_window();
            }
        }
        cx.notify();
    }

    fn column_menu_anchor(&self) -> Option<(f32, f32)> {
        match &self.popover {
            KanbanPopover::ColumnMenu { anchor, .. } => Some(*anchor),
            KanbanPopover::None => None,
        }
    }

    fn render_board_tabs(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let is_global = self.active_board == LIST_GLOBAL_BOARD;
        let counts = self.store.smart_counts();
        let lists = self.store.database().lists.clone();

        h_dir()
            .w_full()
            .flex_shrink_0()
            .px(px(16.0))
            .py(px(8.0))
            .gap(px(8.0))
            .items_center()
            .bg(pal.surface_bg)
            .border_b_1()
            .border_color(pal.border_hairline)
            .child(
                h_dir()
                    .id("kb-tab-global")
                    .flex_shrink_0()
                    .h(px(30.0))
                    .px(px(10.0))
                    .gap(px(6.0))
                    .rounded(px(R_CONTROL))
                    .items_center()
                    .cursor_pointer()
                    .bg(if is_global {
                        pal.accent_soft
                    } else {
                        gpui_kit::transparent_black()
                    })
                    .border_1()
                    .border_color(if is_global {
                        pal.accent
                    } else {
                        pal.border_hairline
                    })
                    .hover(|s| s.bg(pal.wash_strong))
                    .on_click(cx.listener(|this, _, _, cx| {
                        if this.active_board != LIST_GLOBAL_BOARD {
                            this.active_board = LIST_GLOBAL_BOARD.to_string();
                            this.add_target_status_id = None;
                            this.renaming_status = None;
                            this.popover = KanbanPopover::None;
                            cx.notify();
                        }
                    }))
                    .child(lucide_svg("columns-3", 13.5).text_color(if is_global {
                        pal.accent_text
                    } else {
                        pal.text_secondary
                    }))
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(if is_global {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(if is_global {
                                pal.accent_text
                            } else {
                                pal.text_primary
                            })
                            .whitespace_nowrap()
                            .child(i18n::tr_zh("全局看板")),
                    )
                    .child(
                        div()
                            .px(px(5.5))
                            .py(px(0.5))
                            .rounded(px(99.0))
                            .bg(pal.control_track)
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .child(counts.all_active.to_string()),
                    ),
            )
            .child(div().w(px(1.0)).h(px(18.0)).bg(pal.divider).flex_shrink_0())
            .child(
                h_dir()
                    .id("kb-project-tabs-scroll")
                    .flex_1()
                    .min_w_0()
                    .gap(px(6.0))
                    .items_center()
                    .overflow_x_scrollbar()
                    .children(lists.into_iter().map(|list| {
                        let active = self.active_board == list.id;
                        let active_cnt = self.store.active_count_for_list(&list.id);
                        let dot_hex = status_color_hex(&list.color);
                        let lid = list.id.clone();
                        h_dir()
                            .id(SharedString::from(format!("kb-tab-{}", list.id)))
                            .flex_shrink_0()
                            .h(px(30.0))
                            .px(px(10.0))
                            .gap(px(6.0))
                            .rounded(px(R_CONTROL))
                            .items_center()
                            .cursor_pointer()
                            .bg(if active {
                                pal.accent_soft
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .border_1()
                            .border_color(if active {
                                pal.accent
                            } else {
                                pal.border_hairline
                            })
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if this.active_board != lid {
                                    this.active_board = lid.clone();
                                    this.add_target_status_id = None;
                                    this.renaming_status = None;
                                    this.popover = KanbanPopover::None;
                                    cx.notify();
                                }
                            }))
                            .child(
                                div()
                                    .size(px(8.0))
                                    .rounded(px(99.0))
                                    .bg(hex_alpha(dot_hex, 0xFF)),
                            )
                            .child(
                                div()
                                    .max_w(px(160.0))
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(if active {
                                        FontWeight::SEMIBOLD
                                    } else {
                                        FontWeight::MEDIUM
                                    })
                                    .text_color(if active {
                                        pal.accent_text
                                    } else {
                                        pal.text_primary
                                    })
                                    .truncate()
                                    .child(list.name),
                            )
                            .when(active_cnt > 0, |row| {
                                row.child(
                                    div()
                                        .px(px(5.0))
                                        .py(px(0.5))
                                        .rounded(px(99.0))
                                        .bg(pal.control_track)
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_secondary)
                                        .child(active_cnt.to_string()),
                                )
                            })
                    })),
            )
            .child(
                h_dir()
                    .flex_shrink_0()
                    .w(px(168.0))
                    .h(px(30.0))
                    .px(px(8.0))
                    .gap(px(5.0))
                    .items_center()
                    .rounded(px(R_CONTROL))
                    .bg(pal.window_bg)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .child(lucide_svg("folder-plus", 13.0).text_color(pal.text_muted))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Input::new(&self.new_board_input).appearance(false)),
                    ),
            )
    }

    fn render_toolbar(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let is_global = self.active_board == LIST_GLOBAL_BOARD;
        let board_for_add = self.active_board.clone();
        let lists = self.store.database().lists.clone();

        h_dir()
            .w_full()
            .flex_shrink_0()
            .px(px(16.0))
            .py(px(8.0))
            .gap(px(10.0))
            .items_center()
            .justify_between()
            .child(
                h_dir()
                    .flex_1()
                    .min_w_0()
                    .gap(px(10.0))
                    .items_center()
                    .child(
                        h_dir()
                            .w(px(250.0))
                            .flex_shrink_0()
                            .h(px(30.0))
                            .px(px(9.0))
                            .gap(px(6.0))
                            .items_center()
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .child(lucide_svg("search", 13.0).text_color(pal.text_muted))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .child(Input::new(&self.search_input).appearance(false)),
                            )
                            .when(!self.search_query.trim().is_empty(), |row| {
                                row.child(
                                    div()
                                        .id("kb-search-clear")
                                        .size(px(18.0))
                                        .rounded(px(99.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .on_click(cx.listener(|this, _, window, cx| {
                                            this.search_query.clear();
                                            this.search_input
                                                .update(cx, |s, cx| s.set_value("", window, cx));
                                            cx.notify();
                                        }))
                                        .child(lucide_svg("x", 11.0).text_color(pal.text_muted)),
                                )
                            }),
                    )
                    .when(is_global, |row| {
                        let all_active = self.global_project_filter.is_none();
                        let inbox_active =
                            self.global_project_filter.as_deref() == Some(LIST_TASKS);
                        row.child(
                            h_dir()
                                .id("kb-global-filter-strip")
                                .flex_1()
                                .min_w_0()
                                .gap(px(5.0))
                                .items_center()
                                .overflow_x_scrollbar()
                                .child(
                                    div()
                                        .id("kb-filter-all")
                                        .flex_shrink_0()
                                        .h(px(26.0))
                                        .px(px(9.0))
                                        .rounded(px(99.0))
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .bg(if all_active {
                                            pal.accent_soft
                                        } else {
                                            pal.surface_bg
                                        })
                                        .border_1()
                                        .border_color(if all_active {
                                            pal.accent
                                        } else {
                                            pal.border_hairline
                                        })
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if all_active {
                                            pal.accent_text
                                        } else {
                                            pal.text_secondary
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.global_project_filter = None;
                                            cx.notify();
                                        }))
                                        .child(i18n::tr_zh("全部项目")),
                                )
                                .child(
                                    div()
                                        .id("kb-filter-inbox")
                                        .flex_shrink_0()
                                        .h(px(26.0))
                                        .px(px(9.0))
                                        .rounded(px(99.0))
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .bg(if inbox_active {
                                            pal.accent_soft
                                        } else {
                                            pal.surface_bg
                                        })
                                        .border_1()
                                        .border_color(if inbox_active {
                                            pal.accent
                                        } else {
                                            pal.border_hairline
                                        })
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if inbox_active {
                                            pal.accent_text
                                        } else {
                                            pal.text_secondary
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            this.global_project_filter =
                                                Some(LIST_TASKS.to_string());
                                            cx.notify();
                                        }))
                                        .child(i18n::tr_zh("收集箱")),
                                )
                                .children(lists.into_iter().map(|list| {
                                    let active = self.global_project_filter.as_deref()
                                        == Some(list.id.as_str());
                                    let lid = list.id.clone();
                                    div()
                                        .id(SharedString::from(format!("kb-filter-{}", list.id)))
                                        .flex_shrink_0()
                                        .h(px(26.0))
                                        .px(px(9.0))
                                        .rounded(px(99.0))
                                        .flex()
                                        .items_center()
                                        .cursor_pointer()
                                        .bg(if active {
                                            pal.accent_soft
                                        } else {
                                            pal.surface_bg
                                        })
                                        .border_1()
                                        .border_color(if active {
                                            pal.accent
                                        } else {
                                            pal.border_hairline
                                        })
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(if active {
                                            pal.accent_text
                                        } else {
                                            pal.text_secondary
                                        })
                                        .on_click(cx.listener(move |this, _, _, cx| {
                                            this.global_project_filter = Some(lid.clone());
                                            cx.notify();
                                        }))
                                        .child(list.name)
                                })),
                        )
                    }),
            )
            .child(
                h_dir()
                    .flex_shrink_0()
                    .gap(px(6.0))
                    .items_center()
                    .child(
                        h_dir()
                            .id("kb-toolbar-add-col")
                            .h(px(30.0))
                            .px(px(10.0))
                            .gap(px(5.0))
                            .rounded(px(R_CONTROL))
                            .items_center()
                            .cursor_pointer()
                            .bg(pal.surface_bg)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                let color = {
                                    let len = this.store.board_statuses(&board_for_add).len();
                                    kanban_status_palette_color(len)
                                };
                                let default_name = i18n::tr_zh_str("新状态");
                                match this.store.add_kanban_status(
                                    &board_for_add,
                                    &default_name,
                                    None,
                                    color,
                                ) {
                                    Ok(st) => {
                                        this.add_target_status_id = None;
                                        this.begin_rename_status(
                                            &board_for_add,
                                            &st.id,
                                            window,
                                            cx,
                                        );
                                        this.status_notice =
                                            Some(i18n::tr_zh_str("已新增看板状态列"));
                                        this.notify_peer_todo_window();
                                        cx.notify();
                                    }
                                    Err(e) => this.report_store_error(&e),
                                }
                            }))
                            .child(lucide_svg("plus", 13.5).text_color(pal.text_primary))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_primary)
                                    .whitespace_nowrap()
                                    .child(i18n::tr_zh("新建状态列")),
                            ),
                    ),
            )
    }

    fn query_board_tasks(&self) -> Vec<TodoTask> {
        let is_global = self.active_board == LIST_GLOBAL_BOARD;
        let q = self.search_query.trim();
        let mut tasks = if is_global {
            self.store.query_tasks(LIST_ALL, q)
        } else {
            self.store.query_tasks(&self.active_board, q)
        };
        if is_global {
            if let Some(ref filter_list_id) = self.global_project_filter {
                tasks.retain(|t| &t.list_id == filter_list_id);
            }
        }
        tasks
    }

    fn render_board_columns(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let board_id = self.active_board.clone();
        let is_global = board_id == LIST_GLOBAL_BOARD;
        let statuses = self.store.board_statuses(&board_id);
        let tasks = self.query_board_tasks();

        let mut buckets: Vec<Vec<TodoTask>> = vec![Vec::new(); statuses.len()];
        let mut index_by_id: HashMap<String, usize> = HashMap::new();
        for (idx, status) in statuses.iter().enumerate() {
            index_by_id.insert(status.id.clone(), idx);
        }
        for task in tasks {
            let effective = resolve_effective_status_id(&task, &statuses, is_global);
            if let Some(&idx) = index_by_id.get(&effective) {
                buckets[idx].push(task);
            } else if let Some(first) = buckets.first_mut() {
                first.push(task);
            }
        }

        let board_for_add = board_id.clone();
        let add_column_btn = h_dir()
            .id("kb-canvas-add-col")
            .flex_shrink_0()
            .h(px(40.0))
            .px(px(14.0))
            .gap(px(6.0))
            .items_center()
            .rounded(px(12.0))
            .bg(pal.surface_bg)
            .border_1()
            .border_color(pal.border_hairline)
            .cursor_pointer()
            .hover(|s| s.bg(pal.wash_strong))
            .on_click(cx.listener(move |this, _, window, cx| {
                let color = {
                    let len = this.store.board_statuses(&board_for_add).len();
                    kanban_status_palette_color(len)
                };
                let default_name = i18n::tr_zh_str("新状态");
                match this
                    .store
                    .add_kanban_status(&board_for_add, &default_name, None, color)
                {
                    Ok(st) => {
                        this.add_target_status_id = None;
                        this.begin_rename_status(&board_for_add, &st.id, window, cx);
                        this.status_notice = Some(i18n::tr_zh_str("已新增看板状态列"));
                        this.notify_peer_todo_window();
                        cx.notify();
                    }
                    Err(e) => this.report_store_error(&e),
                }
            }))
            .child(lucide_svg("plus", 14.0).text_color(pal.text_primary))
            .child(
                div()
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::MEDIUM)
                    .text_color(pal.text_primary)
                    .whitespace_nowrap()
                    .child(i18n::tr_zh("新建状态列")),
            );

        h_dir()
            .id("kb-board-scroll")
            .flex_1()
            .min_h_0()
            .min_w_0()
            .w_full()
            .items_start()
            .gap(px(12.0))
            .px(px(16.0))
            .pt(px(4.0))
            .pb(px(12.0))
            .overflow_x_scrollbar()
            .on_mouse_down(
                MouseButton::Left,
                cx.listener(|this, _, window, cx| {
                    if !matches!(this.popover, KanbanPopover::None) {
                        this.popover = KanbanPopover::None;
                    }
                    this.release_input_focus(window, cx);
                }),
            )
            .children(statuses.iter().enumerate().map(|(idx, status)| {
                self.render_column(&board_id, is_global, status, &buckets[idx], pal, cx)
            }))
            .child(add_column_btn)
    }

    fn render_column(
        &self,
        board_id: &str,
        is_global: bool,
        status: &KanbanStatus,
        tasks: &[TodoTask],
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let color_hex = status_color_hex(&status.color);
        let dot_color = hex_alpha(color_hex, 0xFF);
        let drop_bg = hex_alpha(color_hex, if pal.dark { 0x26 } else { 0x14 });
        let drop_border = hex_alpha(color_hex, if pal.dark { 0x55 } else { 0x3D });

        let board_drop = board_id.to_string();
        let status_drop = status.id.clone();
        let board_toggle = board_id.to_string();
        let status_toggle = status.id.clone();

        if status.collapsed {
            let tip = format!("{} · {}", i18n::tr_zh_str(&status.name), tasks.len());
            return v_flex()
                .id(SharedString::from(format!(
                    "kb-col-collapsed-{board_id}-{}",
                    status.id
                )))
                .w(px(KANBAN_COLLAPSED_WIDTH_DIP))
                .h_full()
                .min_h_0()
                .flex_shrink_0()
                .rounded(px(12.0))
                .bg(pal.surface_bg)
                .border_1()
                .border_color(pal.border_hairline)
                .items_center()
                .py(px(10.0))
                .gap(px(8.0))
                .cursor_pointer()
                .hover(|s| s.border_color(dot_color))
                .tooltip(move |w, cx| Tooltip::new(SharedString::from(tip.clone())).build(w, cx))
                .drag_over::<DraggedTaskPayload>(move |s, _, _, _| {
                    s.bg(drop_bg).border_color(drop_border)
                })
                .on_drop(cx.listener(move |this, payload: &DraggedTaskPayload, _, cx| {
                    this.apply_kanban_drop(&payload.task_id, &board_drop, &status_drop, cx);
                }))
                .on_click(cx.listener(move |this, _, _, cx| {
                    if let Err(e) = this
                        .store
                        .toggle_kanban_status_collapsed(&board_toggle, &status_toggle)
                    {
                        this.report_store_error(&e);
                    } else {
                        this.notify_peer_todo_window();
                    }
                    cx.notify();
                }))
                .child(
                    div()
                        .size(px(26.0))
                        .rounded(px(R_CONTROL))
                        .flex()
                        .items_center()
                        .justify_center()
                        .child(
                            lucide_svg(icon_chevron_forward(), 13.5)
                                .text_color(pal.text_secondary),
                        ),
                )
                .child(div().size(px(9.0)).rounded(px(99.0)).bg(dot_color))
                .child(
                    div()
                        .px(px(6.0))
                        .py(px(2.0))
                        .rounded(px(99.0))
                        .bg(pal.control_track)
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::SEMIBOLD)
                        .text_color(pal.text_primary)
                        .child(tasks.len().to_string()),
                )
                .into_any_element();
        }

        let is_renaming = matches!(
            &self.renaming_status,
            Some((b, s)) if b == board_id && s == &status.id
        );
        let board_menu = board_id.to_string();
        let status_menu = status.id.clone();
        let status_add = status.id.clone();
        let board_collapse = board_id.to_string();
        let status_collapse = status.id.clone();

        let name_node: gpui_kit::AnyElement = if is_renaming {
            div()
                .flex_1()
                .min_w_0()
                .px(px(6.0))
                .py(px(2.0))
                .rounded(px(5.0))
                .bg(pal.window_bg)
                .border_1()
                .border_color(pal.accent)
                .child(Input::new(&self.rename_status_input).appearance(false))
                .into_any_element()
        } else {
            truncated_text_with_tooltip(
                SharedString::from(format!("kb-col-name-{board_id}-{}", status.id)),
                i18n::tr_zh_str(&status.name),
                crate::typography::TYPE_BODY,
                FontWeight::SEMIBOLD,
                pal.text_primary,
            )
            .flex_1()
            .into_any_element()
        };

        let header = h_dir()
            .w_full()
            .flex_shrink_0()
            .px(px(11.0))
            .py(px(9.0))
            .gap(px(6.0))
            .items_center()
            .border_b_1()
            .border_color(pal.divider)
            .child(div().size(px(9.0)).rounded(px(99.0)).bg(dot_color))
            .child(name_node)
            .child(
                div()
                    .px(px(6.5))
                    .py(px(1.0))
                    .rounded(px(99.0))
                    .bg(pal.control_track)
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_secondary)
                    .child(tasks.len().to_string()),
            )
            .child(
                div()
                    .id(SharedString::from(format!(
                        "kb-col-add-{board_id}-{}",
                        status.id
                    )))
                    .size(px(24.0))
                    .flex_shrink_0()
                    .rounded(px(R_CONTROL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(pal.wash_strong))
                    .tooltip(|w, cx| Tooltip::new(i18n::tr_zh("在此列新建任务")).build(w, cx))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, window, cx| {
                        cx.stop_propagation();
                        this.add_target_status_id = Some(status_add.clone());
                        this.new_task_input.update(cx, |s, cx| s.focus(window, cx));
                        cx.notify();
                    }))
                    .child(lucide_svg("plus", 13.5).text_color(pal.text_secondary)),
            )
            .child(
                div()
                    .id(SharedString::from(format!(
                        "kb-col-collapse-{board_id}-{}",
                        status.id
                    )))
                    .size(px(24.0))
                    .flex_shrink_0()
                    .rounded(px(R_CONTROL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(pal.wash_strong))
                    .tooltip(|w, cx| Tooltip::new(i18n::tr_zh("折叠此状态列")).build(w, cx))
                    .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                    .on_click(cx.listener(move |this, _, _, cx| {
                        cx.stop_propagation();
                        if let Err(e) = this
                            .store
                            .toggle_kanban_status_collapsed(&board_collapse, &status_collapse)
                        {
                            this.report_store_error(&e);
                        } else {
                            this.notify_peer_todo_window();
                        }
                        cx.notify();
                    }))
                    .child(lucide_svg("chevron-down", 13.0).text_color(pal.text_secondary)),
            )
            .child(
                div()
                    .id(SharedString::from(format!(
                        "kb-col-menu-{board_id}-{}",
                        status.id
                    )))
                    .size(px(24.0))
                    .flex_shrink_0()
                    .rounded(px(R_CONTROL))
                    .flex()
                    .items_center()
                    .justify_center()
                    .cursor_pointer()
                    .hover(|s| s.bg(pal.wash_strong))
                    .tooltip(|w, cx| {
                        Tooltip::new(i18n::tr_zh("状态列选项：重命名、改色、排序、类型与删除"))
                            .build(w, cx)
                    })
                    .on_mouse_down(
                        MouseButton::Left,
                        cx.listener(move |this, ev: &MouseDownEvent, window, cx| {
                            cx.stop_propagation();
                            let ax: f32 = ev.position.x.into();
                            let ay: f32 = ev.position.y.into();
                            this.popover = KanbanPopover::ColumnMenu {
                                board_id: board_menu.clone(),
                                status_id: status_menu.clone(),
                                anchor: (ax, ay),
                                confirm_delete: false,
                            };
                            this.release_input_focus(window, cx);
                        }),
                    )
                    .child(lucide_svg("ellipsis", 15.0).text_color(pal.text_secondary)),
            );

        let cards: Vec<gpui_kit::AnyElement> = tasks
            .iter()
            .map(|task| self.render_card(is_global, task, pal, cx).into_any_element())
            .collect();

        let body = div()
            .id(SharedString::from(format!(
                "kb-col-body-{board_id}-{}",
                status.id
            )))
            .flex_1()
            .min_h_0()
            .w_full()
            .overflow_y_scrollbar()
            .child(
                v_flex()
                    .w_full()
                    .gap(px(8.0))
                    .p(px(8.0))
                    .when(tasks.is_empty(), |col| {
                        col.child(
                            div()
                                .w_full()
                                .px(px(8.0))
                                .py(px(22.0))
                                .text_center()
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(FontWeight::MEDIUM)
                                .text_color(pal.text_muted)
                                .child(i18n::tr_zh("拖拽任务卡片到此列")),
                        )
                    })
                    .children(cards),
            );

        v_flex()
            .id(SharedString::from(format!("kb-col-{board_id}-{}", status.id)))
            .w(px(KANBAN_COLUMN_WIDTH_DIP))
            .h_full()
            .min_h_0()
            .flex_shrink_0()
            .rounded(px(12.0))
            .bg(pal.surface_bg)
            .border_1()
            .border_color(pal.border_hairline)
            .overflow_hidden()
            .drag_over::<DraggedTaskPayload>(move |s, _, _, _| {
                s.bg(drop_bg).border_color(drop_border)
            })
            .on_drop(cx.listener(move |this, payload: &DraggedTaskPayload, _, cx| {
                this.apply_kanban_drop(&payload.task_id, &board_drop, &status_drop, cx);
            }))
            .child(header)
            .child(body)
            .into_any_element()
    }

    fn render_card(
        &self,
        is_global: bool,
        task: &TodoTask,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> impl IntoElement {
        let selected = self.selected_task_id.as_deref() == Some(task.id.as_str());
        let tid_select = task.id.clone();
        let tid_toggle = task.id.clone();
        let tid_star = task.id.clone();
        let is_dark = self.dark;
        let accent = self.accent.clone();

        let steps_total = task.steps.len();
        let steps_done = task.steps.iter().filter(|s| s.completed).count();
        let has_steps = steps_total > 0;
        let has_assignee = !task.assignee.trim().is_empty();
        let today = Local::now().date_naive();
        let (due_label, due_urgency) =
            describe_due_date_i18n(&task.due_date, today, task.completed);
        let due_color = match due_urgency {
            DueUrgency::Overdue => pal.danger,
            DueUrgency::Today => pal.accent_text,
            DueUrgency::Tomorrow => pal.warning,
            DueUrgency::Upcoming => pal.text_secondary,
            DueUrgency::Archived | DueUrgency::None => pal.text_muted,
        };
        let show_meta = due_urgency != DueUrgency::None || has_steps || has_assignee || is_global;
        let project_name = if is_global {
            self.resolve_list_display_name(&task.list_id)
        } else {
            String::new()
        };

        let drag_payload = DraggedTaskPayload {
            task_id: task.id.clone(),
            title: task.title.clone(),
        };

        let card_bg = if selected {
            pal.accent_soft
        } else {
            pal.surface_elevated
        };
        let card_border = if selected {
            pal.accent
        } else {
            pal.border_hairline
        };

        let title_lines: Vec<String> = task
            .title
            .replace("\r\n", "\n")
            .replace('\r', "\n")
            .lines()
            .take(4)
            .map(|s| s.to_string())
            .collect();

        v_flex()
            .id(SharedString::from(format!("kb-card-{}", task.id)))
            .w_full()
            .gap(px(6.0))
            .px(px(10.0))
            .py(px(9.0))
            .rounded(px(8.0))
            .bg(card_bg)
            .border_1()
            .border_color(card_border)
            .shadow(pill_shadows(pal.dark))
            .hover(move |s| s.bg(if selected { pal.accent_soft } else { pal.wash }))
            .cursor_pointer()
            .on_drag(drag_payload, move |payload, _, _, cx| {
                let title = payload.title.clone();
                let acc = accent.clone();
                cx.new(|_| DraggedTaskPreview {
                    title,
                    dark: is_dark,
                    accent: acc,
                })
            })
            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
            .on_click(cx.listener(move |this, _, window, cx| {
                cx.stop_propagation();
                this.select_task(&tid_select, window, cx);
            }))
            .child(
                h_dir()
                    .w_full()
                    .items_start()
                    .gap(px(7.0))
                    .child(
                        div()
                            .id(SharedString::from(format!("kb-chk-{}", task.id)))
                            .mt(px(1.5))
                            .size(px(16.0))
                            .flex_shrink_0()
                            .rounded(px(99.0))
                            .border_1()
                            .border_color(if task.completed {
                                pal.accent
                            } else {
                                pal.border_strong
                            })
                            .bg(if task.completed {
                                pal.accent
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                if let Err(e) = this.store.toggle_completed(&tid_toggle) {
                                    this.report_store_error(&e);
                                } else {
                                    this.notify_peer_todo_window();
                                }
                                this.release_input_focus(window, cx);
                            }))
                            .when(task.completed, |d| {
                                d.child(lucide_svg("check", 10.0).text_color(pal.on_accent))
                            }),
                    )
                    .child(
                        v_flex()
                            .flex_1()
                            .min_w_0()
                            .gap(px(1.5))
                            .children(title_lines.into_iter().map(|line| {
                                div()
                                    .w_full()
                                    .min_w_0()
                                    .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(if task.completed {
                                        pal.text_muted
                                    } else {
                                        pal.text_primary
                                    })
                                    .when(task.completed, |d| d.line_through())
                                    .child(if line.is_empty() { " ".to_string() } else { line })
                            })),
                    )
                    .child(
                        div()
                            .id(SharedString::from(format!("kb-star-{}", task.id)))
                            .mt(px(-2.0))
                            .size(px(22.0))
                            .flex_shrink_0()
                            .rounded(px(R_CONTROL))
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                            .on_click(cx.listener(move |this, _, window, cx| {
                                cx.stop_propagation();
                                if let Err(e) = this.store.toggle_important(&tid_star) {
                                    this.report_store_error(&e);
                                } else {
                                    this.notify_peer_todo_window();
                                }
                                this.release_input_focus(window, cx);
                            }))
                            .child(lucide_svg("star", 13.0).text_color(if task.important {
                                pal.warning
                            } else {
                                pal.text_muted
                            })),
                    ),
            )
            .when(show_meta, |col| {
                col.child(
                    h_dir()
                        .w_full()
                        .gap(px(7.0))
                        .flex_wrap()
                        .items_center()
                        .when(is_global, |row| {
                            row.child(
                                h_dir()
                                    .px(px(5.5))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(pal.control_track)
                                    .gap(px(3.5))
                                    .items_center()
                                    .child(lucide_svg("folder", 10.5).text_color(pal.text_muted))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(project_name),
                                    ),
                            )
                        })
                        .when(due_urgency != DueUrgency::None, |row| {
                            row.child(
                                h_dir()
                                    .gap(px(3.0))
                                    .items_center()
                                    .child(lucide_svg("calendar", 11.0).text_color(due_color))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(due_color)
                                            .child(due_label.clone()),
                                    ),
                            )
                        })
                        .when(has_steps, |row| {
                            row.child(
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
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
                        .when(has_assignee, |row| {
                            row.child(
                                h_dir()
                                    .px(px(5.5))
                                    .py(px(1.0))
                                    .rounded(px(4.0))
                                    .bg(hex_alpha(0x2563EB, if pal.dark { 0x22 } else { 0x10 }))
                                    .gap(px(3.0))
                                    .items_center()
                                    .child(
                                        lucide_svg("user-check", 10.5).text_color(pal.accent_text),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.accent_text)
                                            .child(task.assignee.clone()),
                                    ),
                            )
                        }),
                )
            })
    }

    fn render_bottom_add_bar(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let is_global = self.active_board == LIST_GLOBAL_BOARD;
        let target_status_chip = self.add_target_status_id.as_ref().and_then(|sid| {
            self.store
                .board_statuses(&self.active_board)
                .into_iter()
                .find(|s| &s.id == sid)
                .map(|s| (i18n::tr_zh_str(&s.name), status_color_hex(&s.color)))
        });
        let target_project_name = if is_global {
            let list_id = self
                .global_project_filter
                .as_deref()
                .unwrap_or(LIST_TASKS);
            Some(self.resolve_list_display_name(list_id))
        } else {
            None
        };

        div()
            .w_full()
            .flex_shrink_0()
            .px(px(16.0))
            .pb(px(10.0))
            .child(
                h_dir()
                    .w_full()
                    .px(px(12.0))
                    .py(px(8.0))
                    .gap(px(8.0))
                    .items_center()
                    .rounded(px(10.0))
                    .bg(pal.surface_bg)
                    .border_1()
                    .border_color(pal.border_hairline)
                    .shadow(pill_shadows(pal.dark))
                    .child(lucide_svg("plus", 15.0).text_color(pal.accent_text))
                    .when_some(target_project_name, |row, proj_name| {
                        row.child(
                            h_dir()
                                .flex_shrink_0()
                                .gap(px(4.0))
                                .px(px(7.0))
                                .py(px(2.5))
                                .rounded(px(99.0))
                                .bg(pal.control_track)
                                .items_center()
                                .child(lucide_svg("folder", 11.0).text_color(pal.text_secondary))
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .whitespace_nowrap()
                                        .child(proj_name),
                                ),
                        )
                    })
                    .when_some(target_status_chip, |row, (label, chip_hex)| {
                        row.child(
                            h_dir()
                                .id("kb-add-target-chip")
                                .flex_shrink_0()
                                .gap(px(4.0))
                                .px(px(7.5))
                                .py(px(2.5))
                                .rounded(px(99.0))
                                .bg(hex_alpha(chip_hex, if pal.dark { 0x26 } else { 0x14 }))
                                .border_1()
                                .border_color(hex_alpha(
                                    chip_hex,
                                    if pal.dark { 0x55 } else { 0x3D },
                                ))
                                .items_center()
                                .child(
                                    lucide_svg("columns-3", 10.5)
                                        .text_color(hex_alpha(chip_hex, 0xFF)),
                                )
                                .child(
                                    div()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_primary)
                                        .whitespace_nowrap()
                                        .child(label),
                                )
                                .child(
                                    div()
                                        .id("kb-add-target-clear")
                                        .size(px(14.0))
                                        .rounded(px(99.0))
                                        .flex()
                                        .items_center()
                                        .justify_center()
                                        .cursor_pointer()
                                        .hover(|s| s.bg(pal.wash_strong))
                                        .on_mouse_down(MouseButton::Left, |_, _, cx| {
                                            cx.stop_propagation()
                                        })
                                        .on_click(cx.listener(|this, _, _, cx| {
                                            cx.stop_propagation();
                                            this.add_target_status_id = None;
                                            cx.notify();
                                        }))
                                        .child(
                                            lucide_svg("x", 10.0).text_color(pal.text_secondary),
                                        ),
                                ),
                        )
                    })
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .child(Textarea::new(&self.new_task_input).appearance(false)),
                    )
                    .child(
                        Button::new("kb-add-task-submit")
                            .primary()
                            .h(crate::typography::spx(BTN_H_COMPACT))
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .px(crate::typography::spx(10.0))
                            .label(i18n::tr_zh("添加"))
                            .on_click(cx.listener(|this, _, window, cx| {
                                let raw = this.new_task_input.read(cx).value().trim().to_string();
                                if !raw.is_empty() && this.add_new_task(&raw) {
                                    this.new_task_input
                                        .update(cx, |s, cx| s.set_value("", window, cx));
                                }
                                cx.notify();
                            })),
                    ),
            )
    }

    #[allow(clippy::too_many_arguments)]
    fn render_status_pills(
        &self,
        prefix: &'static str,
        board_id: &str,
        statuses: &[KanbanStatus],
        active_sid: &str,
        task_id: &str,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> gpui_kit::AnyElement {
        let mut pills: Vec<gpui_kit::AnyElement> = Vec::with_capacity(statuses.len());
        for st in statuses {
            let active = st.id == active_sid;
            let hex = status_color_hex(&st.color);
            let bid = board_id.to_string();
            let sid = st.id.clone();
            let tid = task_id.to_string();
            pills.push(
                h_dir()
                    .id(SharedString::from(format!("{prefix}-{}-{}", st.id, tid)))
                    .h(px(26.0))
                    .px(px(8.0))
                    .gap(px(5.0))
                    .rounded(px(99.0))
                    .items_center()
                    .cursor_pointer()
                    .bg(if active {
                        hex_alpha(hex, if pal.dark { 0x33 } else { 0x1A })
                    } else {
                        pal.window_bg
                    })
                    .border_1()
                    .border_color(if active {
                        hex_alpha(hex, 0xFF)
                    } else {
                        pal.border_hairline
                    })
                    .hover(|s| s.bg(pal.wash_strong))
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.apply_kanban_drop(&tid, &bid, &sid, cx);
                    }))
                    .child(div().size(px(7.0)).rounded(px(99.0)).bg(hex_alpha(hex, 0xFF)))
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(if active {
                                FontWeight::SEMIBOLD
                            } else {
                                FontWeight::MEDIUM
                            })
                            .text_color(pal.text_primary)
                            .child(i18n::tr_zh(&st.name)),
                    )
                    .into_any_element(),
            );
        }
        h_dir()
            .w_full()
            .gap(px(5.0))
            .flex_wrap()
            .children(pills)
            .into_any_element()
    }

    fn render_detail_drawer(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> Option<gpui_kit::AnyElement> {
        let task_id = self.selected_task_id.as_deref()?;
        let task = self.store.get_task(task_id)?.clone();

        let global_statuses = self.store.global_kanban_statuses();
        let active_global_id = resolve_effective_status_id(&task, &global_statuses, true);
        let has_custom_project = self
            .store
            .database()
            .lists
            .iter()
            .any(|l| l.id == task.list_id);
        let project_statuses = if has_custom_project {
            self.store.kanban_statuses_for_list(&task.list_id)
        } else {
            Vec::new()
        };
        let active_project_id = if has_custom_project {
            resolve_effective_status_id(&task, &project_statuses, false)
        } else {
            String::new()
        };
        let project_pills_el = has_custom_project.then(|| {
            self.render_status_pills(
                "kb-det-pst",
                &task.list_id,
                &project_statuses,
                &active_project_id,
                &task.id,
                pal,
                cx,
            )
        });
        let global_pills_el = self.render_status_pills(
            "kb-det-gst",
            LIST_GLOBAL_BOARD,
            &global_statuses,
            &active_global_id,
            &task.id,
            pal,
            cx,
        );

        let lists = self.store.database().lists.clone();
        let tid_open_todo = task.id.clone();
        let list_open_todo = task.list_id.clone();
        let tid_done = task.id.clone();
        let tid_imp = task.id.clone();
        let tid_myday = task.id.clone();
        let tid_due_today = task.id.clone();
        let tid_due_tmrw = task.id.clone();
        let tid_due_week = task.id.clone();
        let tid_due_clear = task.id.clone();
        let tid_del = task.id.clone();

        let today = Local::now().date_naive();
        let (due_label, _) = describe_due_date_i18n(&task.due_date, today, task.completed);

        let drawer = v_flex()
            .w(px(KANBAN_DETAIL_WIDTH_DIP))
            .h_full()
            .min_h_0()
            .flex_shrink_0()
            .bg(pal.surface_bg)
            .border_l_1()
            .border_color(pal.border_hairline)
            .child(
                h_dir()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(14.0))
                    .py(px(10.0))
                    .items_center()
                    .justify_between()
                    .border_b_1()
                    .border_color(pal.divider)
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .child(i18n::tr_zh("任务详情")),
                    )
                    .child(
                        h_dir()
                            .gap(px(4.0))
                            .items_center()
                            .child(
                                h_dir()
                                    .id("kb-detail-open-in-todo")
                                    .h(px(26.0))
                                    .px(px(8.0))
                                    .gap(px(4.0))
                                    .rounded(px(R_CONTROL))
                                    .items_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .tooltip(|w, cx| {
                                        Tooltip::new(i18n::tr_zh("在待办清单窗口中打开此任务"))
                                            .build(w, cx)
                                    })
                                    .on_click(move |_, _, _| {
                                        push_host_command(HostUiCommand::ShowTodo {
                                            view: Some(list_open_todo.clone()),
                                            task_id: Some(tid_open_todo.clone()),
                                        });
                                    })
                                    .child(
                                        lucide_svg("external-link", 12.5)
                                            .text_color(pal.text_secondary),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh("待办视图")),
                                    ),
                            )
                            .child(
                                div()
                                    .id("kb-detail-close")
                                    .size(px(26.0))
                                    .rounded(px(R_CONTROL))
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .cursor_pointer()
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.selected_task_id = None;
                                        this.detail_delete_confirm = false;
                                        cx.notify();
                                    }))
                                    .child(lucide_svg("x", 14.0).text_color(pal.text_secondary)),
                            ),
                    ),
            )
            .child(
                div()
                    .id("kb-detail-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .child(
                        v_flex()
                            .w_full()
                            .p(px(14.0))
                            .gap(px(12.0))
                            // 1. 标题与快捷开关
                            .child(
                                v_flex()
                                    .w_full()
                                    .p(px(10.0))
                                    .gap(px(8.0))
                                    .rounded(px(R_CARD))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .child(Textarea::new(&self.detail_title_input).appearance(false))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .gap(px(6.0))
                                            .flex_wrap()
                                            .child(
                                                h_dir()
                                                    .id("kb-det-done")
                                                    .h(px(26.0))
                                                    .px(px(8.0))
                                                    .gap(px(4.5))
                                                    .rounded(px(99.0))
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .bg(if task.completed {
                                                        pal.accent_soft
                                                    } else {
                                                        pal.window_bg
                                                    })
                                                    .border_1()
                                                    .border_color(if task.completed {
                                                        pal.accent
                                                    } else {
                                                        pal.border_hairline
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if let Err(e) =
                                                            this.store.toggle_completed(&tid_done)
                                                        {
                                                            this.report_store_error(&e);
                                                        } else {
                                                            this.notify_peer_todo_window();
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(lucide_svg("square-check", 12.0).text_color(
                                                        if task.completed {
                                                            pal.accent_text
                                                        } else {
                                                            pal.text_secondary
                                                        },
                                                    ))
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(
                                                                crate::typography::TYPE_CAPTION,
                                                            ))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_primary)
                                                            .child(i18n::tr_zh("已完成")),
                                                    ),
                                            )
                                            .child(
                                                h_dir()
                                                    .id("kb-det-star")
                                                    .h(px(26.0))
                                                    .px(px(8.0))
                                                    .gap(px(4.5))
                                                    .rounded(px(99.0))
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .bg(if task.important {
                                                        hex_alpha(
                                                            0xD97706,
                                                            if pal.dark { 0x2A } else { 0x16 },
                                                        )
                                                    } else {
                                                        pal.window_bg
                                                    })
                                                    .border_1()
                                                    .border_color(if task.important {
                                                        pal.warning
                                                    } else {
                                                        pal.border_hairline
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if let Err(e) =
                                                            this.store.toggle_important(&tid_imp)
                                                        {
                                                            this.report_store_error(&e);
                                                        } else {
                                                            this.notify_peer_todo_window();
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(lucide_svg("star", 12.0).text_color(
                                                        if task.important {
                                                            pal.warning
                                                        } else {
                                                            pal.text_secondary
                                                        },
                                                    ))
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(
                                                                crate::typography::TYPE_CAPTION,
                                                            ))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_primary)
                                                            .child(i18n::tr_zh("重要")),
                                                    ),
                                            )
                                            .child(
                                                h_dir()
                                                    .id("kb-det-myday")
                                                    .h(px(26.0))
                                                    .px(px(8.0))
                                                    .gap(px(4.5))
                                                    .rounded(px(99.0))
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .bg(if task.in_my_day {
                                                        pal.accent_soft
                                                    } else {
                                                        pal.window_bg
                                                    })
                                                    .border_1()
                                                    .border_color(if task.in_my_day {
                                                        pal.accent
                                                    } else {
                                                        pal.border_hairline
                                                    })
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if let Err(e) =
                                                            this.store.toggle_my_day(&tid_myday)
                                                        {
                                                            this.report_store_error(&e);
                                                        } else {
                                                            this.notify_peer_todo_window();
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(lucide_svg("sun", 12.0).text_color(
                                                        if task.in_my_day {
                                                            pal.accent_text
                                                        } else {
                                                            pal.text_secondary
                                                        },
                                                    ))
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(
                                                                crate::typography::TYPE_CAPTION,
                                                            ))
                                                            .font_weight(FontWeight::MEDIUM)
                                                            .text_color(pal.text_primary)
                                                            .child(i18n::tr_zh("我的一天")),
                                                    ),
                                            ),
                                    ),
                            )
                            // 2. 看板状态卡（项目看板状态 + 全局看板状态双向可见可切）
                            .child(
                                v_flex()
                                    .w_full()
                                    .p(px(10.0))
                                    .gap(px(9.0))
                                    .rounded(px(R_CARD))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .when_some(project_pills_el, |card, pills| {
                                        card.child(
                                            v_flex()
                                                .w_full()
                                                .gap(px(6.0))
                                                .child(
                                                    div()
                                                        .text_size(crate::typography::fpx(
                                                            crate::typography::TYPE_CAPTION,
                                                        ))
                                                        .font_weight(FontWeight::SEMIBOLD)
                                                        .text_color(pal.text_secondary)
                                                        .child(i18n::tr_zh("项目看板状态")),
                                                )
                                                .child(pills),
                                        )
                                        .child(flat_divider(pal))
                                    })
                                    .child(
                                        v_flex()
                                            .w_full()
                                            .gap(px(6.0))
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh("全局看板状态")),
                                            )
                                            .child(global_pills_el),
                                    ),
                            )
                            // 3. 所属项目清单
                            .child(
                                v_flex()
                                    .w_full()
                                    .p(px(10.0))
                                    .gap(px(6.0))
                                    .rounded(px(R_CARD))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh("所属项目清单")),
                                    )
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .gap(px(5.0))
                                            .flex_wrap()
                                            .child({
                                                let active = task.list_id == LIST_TASKS;
                                                let tid = task.id.clone();
                                                div()
                                                    .id("kb-det-list-inbox")
                                                    .h(px(25.0))
                                                    .px(px(8.0))
                                                    .rounded(px(99.0))
                                                    .flex()
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .bg(if active {
                                                        pal.accent_soft
                                                    } else {
                                                        pal.window_bg
                                                    })
                                                    .border_1()
                                                    .border_color(if active {
                                                        pal.accent
                                                    } else {
                                                        pal.border_hairline
                                                    })
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if let Err(e) = this
                                                            .store
                                                            .move_task_to_list(&tid, LIST_TASKS)
                                                        {
                                                            this.report_store_error(&e);
                                                        } else {
                                                            this.notify_peer_todo_window();
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(i18n::tr_zh("收集箱"))
                                            })
                                            .children(lists.into_iter().map(|list| {
                                                let active = task.list_id == list.id;
                                                let tid = task.id.clone();
                                                let lid = list.id.clone();
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "kb-det-list-{}",
                                                        list.id
                                                    )))
                                                    .h(px(25.0))
                                                    .px(px(8.0))
                                                    .rounded(px(99.0))
                                                    .flex()
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .bg(if active {
                                                        pal.accent_soft
                                                    } else {
                                                        pal.window_bg
                                                    })
                                                    .border_1()
                                                    .border_color(if active {
                                                        pal.accent
                                                    } else {
                                                        pal.border_hairline
                                                    })
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        if let Err(e) =
                                                            this.store.move_task_to_list(&tid, &lid)
                                                        {
                                                            this.report_store_error(&e);
                                                        } else {
                                                            this.notify_peer_todo_window();
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(list.name)
                                            })),
                                    ),
                            )
                            // 4. 截止日期快捷设置 + 跟进人
                            .child(
                                v_flex()
                                    .w_full()
                                    .p(px(10.0))
                                    .gap(px(8.0))
                                    .rounded(px(R_CARD))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .items_center()
                                            .justify_between()
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_secondary)
                                                    .child(i18n::tr_zh("截止日期")),
                                            )
                                            .when(!due_label.is_empty(), |row| {
                                                row.child(
                                                    div()
                                                        .text_size(crate::typography::fpx(
                                                            crate::typography::TYPE_CAPTION,
                                                        ))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.accent_text)
                                                        .child(due_label.clone()),
                                                )
                                            }),
                                    )
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .gap(px(5.0))
                                            .flex_wrap()
                                            .child(
                                                div()
                                                    .id("kb-due-today")
                                                    .h(px(25.0))
                                                    .px(px(8.0))
                                                    .rounded(px(R_CONTROL))
                                                    .flex()
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .bg(pal.window_bg)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .hover(|s| s.bg(pal.wash_strong))
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let d = today_iso_date();
                                                        if let Err(e) = this
                                                            .store
                                                            .update_task_details(
                                                                &tid_due_today,
                                                                None,
                                                                None,
                                                                Some(&d),
                                                                None,
                                                            )
                                                        {
                                                            this.report_store_error(&e);
                                                        } else {
                                                            this.notify_peer_todo_window();
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(i18n::tr_zh("今天")),
                                            )
                                            .child(
                                                div()
                                                    .id("kb-due-tmrw")
                                                    .h(px(25.0))
                                                    .px(px(8.0))
                                                    .rounded(px(R_CONTROL))
                                                    .flex()
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .bg(pal.window_bg)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .hover(|s| s.bg(pal.wash_strong))
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let d = offset_iso_date(1);
                                                        if let Err(e) = this
                                                            .store
                                                            .update_task_details(
                                                                &tid_due_tmrw,
                                                                None,
                                                                None,
                                                                Some(&d),
                                                                None,
                                                            )
                                                        {
                                                            this.report_store_error(&e);
                                                        } else {
                                                            this.notify_peer_todo_window();
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(i18n::tr_zh("明天")),
                                            )
                                            .child(
                                                div()
                                                    .id("kb-due-week")
                                                    .h(px(25.0))
                                                    .px(px(8.0))
                                                    .rounded(px(R_CONTROL))
                                                    .flex()
                                                    .items_center()
                                                    .cursor_pointer()
                                                    .bg(pal.window_bg)
                                                    .border_1()
                                                    .border_color(pal.border_hairline)
                                                    .hover(|s| s.bg(pal.wash_strong))
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_primary)
                                                    .on_click(cx.listener(move |this, _, _, cx| {
                                                        let d = offset_iso_date(7);
                                                        if let Err(e) = this
                                                            .store
                                                            .update_task_details(
                                                                &tid_due_week,
                                                                None,
                                                                None,
                                                                Some(&d),
                                                                None,
                                                            )
                                                        {
                                                            this.report_store_error(&e);
                                                        } else {
                                                            this.notify_peer_todo_window();
                                                        }
                                                        cx.notify();
                                                    }))
                                                    .child(i18n::tr_zh("下周")),
                                            )
                                            .when(!task.due_date.trim().is_empty(), |row| {
                                                row.child(
                                                    div()
                                                        .id("kb-due-clear")
                                                        .h(px(25.0))
                                                        .px(px(8.0))
                                                        .rounded(px(R_CONTROL))
                                                        .flex()
                                                        .items_center()
                                                        .cursor_pointer()
                                                        .bg(pal.window_bg)
                                                        .border_1()
                                                        .border_color(pal.border_hairline)
                                                        .hover(|s| s.bg(pal.wash_strong))
                                                        .text_size(crate::typography::fpx(
                                                            crate::typography::TYPE_CAPTION,
                                                        ))
                                                        .font_weight(FontWeight::MEDIUM)
                                                        .text_color(pal.danger)
                                                        .on_click(cx.listener(
                                                            move |this, _, _, cx| {
                                                                if let Err(e) = this
                                                                    .store
                                                                    .update_task_details(
                                                                        &tid_due_clear,
                                                                        None,
                                                                        None,
                                                                        Some(""),
                                                                        None,
                                                                    )
                                                                {
                                                                    this.report_store_error(&e);
                                                                } else {
                                                                    this.notify_peer_todo_window();
                                                                }
                                                                cx.notify();
                                                            },
                                                        ))
                                                        .child(i18n::tr_zh("清除")),
                                                )
                                            }),
                                    )
                                    .child(flat_divider(pal))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(
                                                lucide_svg("user-check", 13.5)
                                                    .text_color(pal.text_secondary),
                                            )
                                            .child(
                                                div().flex_1().min_w_0().child(
                                                    Input::new(&self.detail_assignee_input)
                                                        .appearance(false),
                                                ),
                                            ),
                                    ),
                            )
                            // 5. 子步骤
                            .child(
                                v_flex()
                                    .w_full()
                                    .p(px(10.0))
                                    .gap(px(6.0))
                                    .rounded(px(R_CARD))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh("子步骤")),
                                    )
                                    .children(task.steps.iter().map(|step| {
                                        let tid_t = task.id.clone();
                                        let sid_t = step.id.clone();
                                        let tid_d = task.id.clone();
                                        let sid_d = step.id.clone();
                                        h_dir()
                                            .w_full()
                                            .gap(px(7.0))
                                            .items_center()
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "kb-step-chk-{}",
                                                        step.id
                                                    )))
                                                    .size(px(15.0))
                                                    .flex_shrink_0()
                                                    .rounded(px(99.0))
                                                    .border_1()
                                                    .border_color(if step.completed {
                                                        pal.accent
                                                    } else {
                                                        pal.border_strong
                                                    })
                                                    .bg(if step.completed {
                                                        pal.accent
                                                    } else {
                                                        gpui_kit::transparent_black()
                                                    })
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            if let Err(e) = this
                                                                .store
                                                                .toggle_step(&tid_t, &sid_t)
                                                            {
                                                                this.report_store_error(&e);
                                                            } else {
                                                                this.notify_peer_todo_window();
                                                            }
                                                            cx.notify();
                                                        },
                                                    ))
                                                    .when(step.completed, |d| {
                                                        d.child(
                                                            lucide_svg("check", 9.5)
                                                                .text_color(pal.on_accent),
                                                        )
                                                    }),
                                            )
                                            .child(
                                                div()
                                                    .flex_1()
                                                    .min_w_0()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(if step.completed {
                                                        pal.text_muted
                                                    } else {
                                                        pal.text_primary
                                                    })
                                                    .when(step.completed, |d| d.line_through())
                                                    .child(step.title.clone()),
                                            )
                                            .child(
                                                div()
                                                    .id(SharedString::from(format!(
                                                        "kb-step-del-{}",
                                                        step.id
                                                    )))
                                                    .size(px(20.0))
                                                    .rounded(px(R_CONTROL))
                                                    .flex()
                                                    .items_center()
                                                    .justify_center()
                                                    .cursor_pointer()
                                                    .hover(|s| s.bg(pal.wash_strong))
                                                    .on_click(cx.listener(
                                                        move |this, _, _, cx| {
                                                            if let Err(e) = this
                                                                .store
                                                                .delete_step(&tid_d, &sid_d)
                                                            {
                                                                this.report_store_error(&e);
                                                            } else {
                                                                this.notify_peer_todo_window();
                                                            }
                                                            cx.notify();
                                                        },
                                                    ))
                                                    .child(
                                                        lucide_svg("x", 11.0)
                                                            .text_color(pal.text_muted),
                                                    ),
                                            )
                                    }))
                                    .child(
                                        h_dir()
                                            .w_full()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(lucide_svg("plus", 12.5).text_color(pal.text_muted))
                                            .child(
                                                div().flex_1().min_w_0().child(
                                                    Input::new(&self.detail_step_input)
                                                        .appearance(false),
                                                ),
                                            ),
                                    ),
                            )
                            // 6. 备注
                            .child(
                                v_flex()
                                    .w_full()
                                    .p(px(10.0))
                                    .gap(px(6.0))
                                    .rounded(px(R_CARD))
                                    .bg(pal.surface_elevated)
                                    .border_1()
                                    .border_color(pal.border_hairline)
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_secondary)
                                            .child(i18n::tr_zh("备注")),
                                    )
                                    .child(Textarea::new(&self.detail_note_input).appearance(false)),
                            ),
                    ),
            )
            .child(
                h_dir()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(14.0))
                    .py(px(9.0))
                    .items_center()
                    .justify_end()
                    .border_t_1()
                    .border_color(pal.divider)
                    .child(if self.detail_delete_confirm {
                        h_dir()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                Button::new("kb-del-cancel")
                                    .ghost()
                                    .h(px(26.0))
                                    .label(i18n::tr_zh("取消"))
                                    .on_click(cx.listener(|this, _, _, cx| {
                                        this.detail_delete_confirm = false;
                                        cx.notify();
                                    })),
                            )
                            .child(
                                Button::new("kb-del-confirm")
                                    .danger()
                                    .h(px(26.0))
                                    .label(i18n::tr_zh("确认删除"))
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if let Err(e) = this.store.delete_task(&tid_del) {
                                            this.report_store_error(&e);
                                        } else {
                                            this.selected_task_id = None;
                                            this.detail_delete_confirm = false;
                                            this.status_notice =
                                                Some(i18n::tr_zh_str("已删除任务"));
                                            this.notify_peer_todo_window();
                                        }
                                        cx.notify();
                                    })),
                            )
                            .into_any_element()
                    } else {
                        h_dir()
                            .id("kb-del-trigger")
                            .h(px(26.0))
                            .px(px(9.0))
                            .gap(px(5.0))
                            .rounded(px(R_CONTROL))
                            .items_center()
                            .cursor_pointer()
                            .hover(|s| {
                                s.bg(hex_alpha(0xE11D48, if pal.dark { 0x26 } else { 0x12 }))
                            })
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.detail_delete_confirm = true;
                                cx.notify();
                            }))
                            .child(lucide_svg("trash-2", 13.0).text_color(pal.danger))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.danger)
                                    .child(i18n::tr_zh("删除任务")),
                            )
                            .into_any_element()
                    }),
            );

        Some(drawer.into_any_element())
    }

    fn render_column_menu_overlay(
        &self,
        window: &Window,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Option<gpui_kit::AnyElement> {
        let KanbanPopover::ColumnMenu {
            board_id,
            status_id,
            anchor,
            confirm_delete,
        } = &self.popover
        else {
            return None;
        };

        let vp = window.viewport_size();
        let vw: f32 = vp.width.into();
        let vh: f32 = vp.height.into();
        let menu_w = 264.0f32;
        let menu_h = 412.0f32;
        let left = anchor.0.clamp(10.0, (vw - menu_w - 10.0).max(10.0));
        let top = anchor.1.clamp(42.0, (vh - menu_h - 14.0).max(42.0));

        let statuses = self.store.board_statuses(board_id);
        let Some(column_idx) = statuses.iter().position(|s| s.id == *status_id) else {
            return None;
        };
        let status = statuses[column_idx].clone();
        let total = statuses.len();
        let board_is_global = board_id == LIST_GLOBAL_BOARD || board_id.trim().is_empty();
        let task_count = self
            .store
            .database()
            .tasks
            .iter()
            .filter(|t| {
                if !board_is_global && t.list_id != *board_id {
                    return false;
                }
                resolve_effective_status_id(t, &statuses, board_is_global) == status.id
            })
            .count();
        let dot_color = hex_alpha(status_color_hex(&status.color), 0xFF);

        let menu_row = |id: &'static str,
                        icon: &'static str,
                        lbl: SharedString,
                        danger: bool,
                        disabled: bool| {
            h_dir()
                .id(id)
                .h(px(32.0))
                .px(px(12.0))
                .gap(px(9.0))
                .items_center()
                .when(!disabled, |row| {
                    row.cursor_pointer().hover(move |s| {
                        s.bg(if danger {
                            hex_alpha(0xE11D48, if pal.dark { 0x26 } else { 0x12 })
                        } else {
                            pal.wash_strong
                        })
                    })
                })
                .child(lucide_svg(icon, 14.0).flex_shrink_0().text_color(if disabled {
                    pal.text_muted
                } else if danger {
                    pal.danger
                } else {
                    pal.text_secondary
                }))
                .child(
                    div()
                        .flex_1()
                        .min_w_0()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_BODY))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(if disabled {
                            pal.text_muted
                        } else if danger {
                            pal.danger
                        } else {
                            pal.text_primary
                        })
                        .truncate()
                        .child(lbl),
                )
        };

        let board_rename = board_id.clone();
        let status_rename = status_id.clone();
        let board_left = board_id.clone();
        let status_left = status_id.clone();
        let board_right = board_id.clone();
        let status_right = status_id.clone();
        let board_color = board_id.clone();
        let status_color = status_id.clone();
        let board_kind = board_id.clone();
        let board_del = board_id.clone();
        let status_del = status_id.clone();
        let board_confirm = board_id.clone();
        let status_confirm = status_id.clone();
        let board_cancel = board_id.clone();
        let status_cancel = status_id.clone();

        let mut col = v_flex()
            .py(px(5.0))
            .child(
                h_dir()
                    .px(px(12.0))
                    .py(px(6.0))
                    .gap(px(7.0))
                    .items_center()
                    .child(div().size(px(9.0)).rounded(px(99.0)).bg(dot_color))
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_primary)
                            .truncate()
                            .child(i18n::tr_zh(&status.name)),
                    )
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh_fmt(
                                "{{count}} 项",
                                &[("count", &task_count.to_string())],
                            )),
                    ),
            )
            .child(
                menu_row(
                    "kb-col-rename",
                    "pencil",
                    i18n::tr_zh("重命名状态列"),
                    false,
                    false,
                )
                .on_click(cx.listener(move |this, _, window, cx| {
                    this.begin_rename_status(&board_rename, &status_rename, window, cx);
                })),
            )
            .when(column_idx > 0, |c| {
                c.child(
                    menu_row(
                        "kb-col-left",
                        "arrow-left",
                        i18n::tr_zh("向左移动一列"),
                        false,
                        false,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(e) = this.store.move_kanban_status(&board_left, &status_left, -1)
                        {
                            this.report_store_error(&e);
                        } else {
                            this.notify_peer_todo_window();
                        }
                        this.popover = KanbanPopover::None;
                        cx.notify();
                    })),
                )
            })
            .when(column_idx + 1 < total, |c| {
                c.child(
                    menu_row(
                        "kb-col-right",
                        "arrow-right",
                        i18n::tr_zh("向右移动一列"),
                        false,
                        false,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        if let Err(e) =
                            this.store.move_kanban_status(&board_right, &status_right, 1)
                        {
                            this.report_store_error(&e);
                        } else {
                            this.notify_peer_todo_window();
                        }
                        this.popover = KanbanPopover::None;
                        cx.notify();
                    })),
                )
            })
            .child(div().my(px(4.0)).child(flat_divider(pal)))
            .child(
                div()
                    .px(px(12.0))
                    .pb(px(5.0))
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_muted)
                    .child(i18n::tr_zh("列颜色")),
            )
            .child(
                h_dir()
                    .px(px(12.0))
                    .pb(px(5.0))
                    .gap(px(8.0))
                    .items_center()
                    .children(KANBAN_STATUS_PALETTE.iter().map(|&cname| {
                        let active = status.color.eq_ignore_ascii_case(cname);
                        let hex = status_color_hex(cname);
                        let b = board_color.clone();
                        let s = status_color.clone();
                        div()
                            .id(SharedString::from(format!("kb-col-clr-{cname}")))
                            .size(px(22.0))
                            .rounded(px(99.0))
                            .bg(hex_alpha(hex, 0xFF))
                            .border_2()
                            .border_color(if active {
                                pal.text_primary
                            } else {
                                gpui_kit::transparent_black()
                            })
                            .flex()
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .on_click(cx.listener(move |this, _, _, cx| {
                                if let Err(e) = this.store.set_kanban_status_color(&b, &s, cname) {
                                    this.report_store_error(&e);
                                } else {
                                    this.notify_peer_todo_window();
                                }
                                this.popover = KanbanPopover::None;
                                cx.notify();
                            }))
                            .when(active, |d| {
                                d.child(lucide_svg("check", 11.0).text_color(pal.on_accent))
                            })
                    })),
            )
            .child(div().my(px(4.0)).child(flat_divider(pal)))
            .child(
                div()
                    .px(px(12.0))
                    .pb(px(4.0))
                    .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                    .font_weight(FontWeight::SEMIBOLD)
                    .text_color(pal.text_muted)
                    .child(i18n::tr_zh("列类型")),
            )
            .child(
                h_dir()
                    .px(px(10.0))
                    .pb(px(4.0))
                    .gap(px(5.0))
                    .children(
                        [
                            (KanbanStatusKind::Todo, "待处理"),
                            (KanbanStatusKind::Doing, "进行中"),
                            (KanbanStatusKind::Done, "完成"),
                        ]
                        .into_iter()
                        .map(|(kind, label)| {
                            let active = status.kind == kind;
                            let b = board_kind.clone();
                            let s = status_id.clone();
                            div()
                                .id(SharedString::from(format!("kb-col-kind-{}", kind.as_str())))
                                .flex_1()
                                .h(px(26.0))
                                .rounded(px(R_CONTROL))
                                .flex()
                                .items_center()
                                .justify_center()
                                .cursor_pointer()
                                .bg(if active {
                                    pal.accent_soft
                                } else {
                                    pal.window_bg
                                })
                                .border_1()
                                .border_color(if active {
                                    pal.accent
                                } else {
                                    pal.border_subtle
                                })
                                .hover(|s| s.bg(pal.wash_strong))
                                .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                                .font_weight(if active {
                                    FontWeight::SEMIBOLD
                                } else {
                                    FontWeight::MEDIUM
                                })
                                .text_color(if active {
                                    pal.accent_text
                                } else {
                                    pal.text_secondary
                                })
                                .on_click(cx.listener(move |this, _, _, cx| {
                                    match this.store.set_kanban_status_kind(&b, &s, kind) {
                                        Ok(_) => {
                                            this.status_notice = Some(i18n::tr_zh_str(
                                                "已更新状态列类型并同步任务完成状态",
                                            ));
                                            this.notify_peer_todo_window();
                                        }
                                        Err(e) => this.report_store_error(&e),
                                    }
                                    this.popover = KanbanPopover::None;
                                    cx.notify();
                                }))
                                .child(i18n::tr_zh(label))
                        }),
                    ),
            )
            .child(div().my(px(4.0)).child(flat_divider(pal)));

        if total <= 1 {
            col = col.child(menu_row(
                "kb-col-del-disabled",
                "trash-2",
                i18n::tr_zh("至少保留一个状态列"),
                false,
                true,
            ));
        } else if *confirm_delete {
            col = col
                .child(
                    menu_row(
                        "kb-col-del-confirm",
                        "trash-2",
                        i18n::tr_zh_fmt(
                            "确认删除（{{count}} 个任务将迁移）",
                            &[("count", &task_count.to_string())],
                        ),
                        true,
                        false,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        match this
                            .store
                            .delete_kanban_status(&board_confirm, &status_confirm)
                        {
                            Ok(true) => {
                                if matches!(
                                    &this.renaming_status,
                                    Some((_, sid)) if sid == &status_confirm
                                ) {
                                    this.renaming_status = None;
                                }
                                if this.add_target_status_id.as_deref()
                                    == Some(status_confirm.as_str())
                                {
                                    this.add_target_status_id = None;
                                }
                                this.status_notice = Some(i18n::tr_zh_str("已删除状态列"));
                                this.notify_peer_todo_window();
                            }
                            Ok(false) => {}
                            Err(e) => this.report_store_error(&e),
                        }
                        this.popover = KanbanPopover::None;
                        cx.notify();
                    })),
                )
                .child(
                    menu_row(
                        "kb-col-del-cancel",
                        "x",
                        i18n::tr_zh("取消"),
                        false,
                        false,
                    )
                    .on_click(cx.listener(move |this, _, _, cx| {
                        this.popover = KanbanPopover::ColumnMenu {
                            board_id: board_cancel.clone(),
                            status_id: status_cancel.clone(),
                            anchor: this.column_menu_anchor().unwrap_or((120.0, 120.0)),
                            confirm_delete: false,
                        };
                        cx.notify();
                    })),
                );
        } else {
            col = col.child(
                menu_row(
                    "kb-col-del",
                    "trash-2",
                    i18n::tr_zh("删除状态列"),
                    true,
                    false,
                )
                .on_click(cx.listener(move |this, _, _, cx| {
                    let anchor = this.column_menu_anchor().unwrap_or((120.0, 120.0));
                    this.popover = KanbanPopover::ColumnMenu {
                        board_id: board_del.clone(),
                        status_id: status_del.clone(),
                        anchor,
                        confirm_delete: true,
                    };
                    cx.notify();
                })),
            );
        }

        Some(
            div()
                .id("kb-popover-backdrop")
                .absolute()
                .inset_0()
                .on_mouse_down(
                    MouseButton::Left,
                    cx.listener(|this, _, _, cx| {
                        this.popover = KanbanPopover::None;
                        cx.notify();
                    }),
                )
                .child(
                    div()
                        .id("kb-popover-card")
                        .absolute()
                        .left(px(left))
                        .top(px(top))
                        .w(px(menu_w))
                        .rounded(px(R_CARD))
                        .bg(pal.surface_elevated)
                        .border_1()
                        .border_color(pal.border_strong)
                        .shadow(floating_shadows(pal.dark))
                        .on_mouse_down(MouseButton::Left, |_, _, cx| cx.stop_propagation())
                        .child(col),
                )
                .into_any_element(),
        )
    }
}

impl Render for KanbanAppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::theme_bridge::sync_window_rem_size(window);
        let cur_locale = i18n::current_locale_code();
        if self.last_locale_code != cur_locale {
            self.last_locale_code = cur_locale.to_string();
            self.refresh_input_placeholders(window, cx);
        }
        if self.detail_sync_dirty {
            if let Some(tid) = self.selected_task_id.clone() {
                self.sync_detail_inputs(&tid, window, cx);
            } else {
                self.detail_sync_dirty = false;
            }
        }

        let pal = GpuiPalette::from_tokens_with_material(
            self.dark,
            &self.accent,
            self.surface_material,
        );
        let is_global = self.active_board == LIST_GLOBAL_BOARD;
        let open_todo_target = if is_global {
            None
        } else {
            Some(self.active_board.clone())
        };
        let board_tasks = self.query_board_tasks();
        let active_cnt = board_tasks.iter().filter(|t| !t.completed).count();
        let done_cnt = board_tasks.iter().filter(|t| t.completed).count();
        let board_title = if is_global {
            i18n::tr_zh_str("全局看板")
        } else {
            self.resolve_list_display_name(&self.active_board)
        };
        let status_summary = self.status_notice.clone().unwrap_or_else(|| {
            i18n::tr_zh_fmt_str(
                "{{board}} · {{active}} 待完成 · {{done}} 已完成",
                &[
                    ("board", board_title.as_str()),
                    ("active", &active_cnt.to_string()),
                    ("done", &done_cnt.to_string()),
                ],
            )
        });

        let detail_drawer = self.render_detail_drawer(pal, cx);
        let popover_overlay = self.render_column_menu_overlay(window, pal, cx);

        v_flex()
            .id("kanban-app-root")
            .track_focus(&self.root_focus)
            .relative()
            .size_full()
            .bg(pal.window_bg)
            .text_color(pal.text_primary)
            // 1. 专属标题栏
            .child(
                TitleBar::new().child(
                    h_dir()
                        .w_full()
                        .min_w_0()
                        .items_center()
                        .justify_between()
                        .pr(px(6.0))
                        .child(
                            h_dir()
                                .min_w_0()
                                .gap(px(8.0))
                                .items_center()
                                .child(tools3000_brand_logo(17.0))
                                .child(
                                    div()
                                        .min_w_0()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_BODY,
                                        ))
                                        .font_weight(FontWeight::SEMIBOLD)
                                        .text_color(pal.text_primary)
                                        .truncate()
                                        .child(SharedString::from(KANBAN_WINDOW_TITLE)),
                                ),
                        )
                        .child(
                            h_dir()
                                .flex_shrink_0()
                                .gap(px(6.0))
                                .items_center()
                                .child(
                                    titlebar_clickable(
                                        h_dir()
                                            .id("kb-open-todo-window")
                                            .h(crate::typography::spx(BTN_H_COMPACT))
                                            .px(crate::typography::spx(9.0))
                                            .rounded(px(R_CONTROL))
                                            .gap(px(5.0))
                                            .items_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong)),
                                    )
                                    .tooltip(|w, cx| {
                                        Tooltip::new(i18n::tr_zh("切换到独立待办清单窗口"))
                                            .build(w, cx)
                                    })
                                    .on_click(move |_, _, _| {
                                        push_host_command(HostUiCommand::ShowTodo {
                                            view: open_todo_target.clone(),
                                            task_id: None,
                                        });
                                    })
                                    .child(
                                        lucide_svg("list", 13.5)
                                            .flex_shrink_0()
                                            .text_color(pal.text_secondary),
                                    )
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_primary)
                                            .whitespace_nowrap()
                                            .child(i18n::tr_zh("待办清单")),
                                    ),
                                )
                                .child(
                                    titlebar_clickable(
                                        div()
                                            .id("kb-toggle-theme")
                                            .size(px(BTN_H_COMPACT))
                                            .rounded(px(R_CONTROL))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.wash_strong)),
                                    )
                                    .tooltip(|w, cx| {
                                        Tooltip::new(i18n::tr_zh("切换深色/浅色主题")).build(w, cx)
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
                                        lucide_svg(if self.dark { "sun" } else { "moon" }, 14.0)
                                            .text_color(pal.text_secondary),
                                    ),
                                ),
                        ),
                ),
            )
            // 2. 看板切换顶栏（全局看板 + 各项目独立看板 + 新建项目）
            .child(self.render_board_tabs(pal, cx))
            // 3. 搜索、按项目筛选与新建状态列工具条
            .child(self.render_toolbar(pal, cx))
            // 4. 主画布（多列泳道 + 底部快速新建）+ 右侧详情抽屉
            .child(
                h_dir()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .w_full()
                    .overflow_hidden()
                    .child(
                        v_flex()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .child(self.render_board_columns(pal, cx))
                            .child(self.render_bottom_add_bar(pal, cx)),
                    )
                    .when_some(detail_drawer, |row, drawer| row.child(drawer)),
            )
            // 5. 底栏状态条
            .child(
                desktop_status_bar(pal)
                    .child(
                        div()
                            .flex_1()
                            .min_w_0()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_secondary)
                            .truncate()
                            .child(status_summary),
                    )
                    .child(
                        h_dir()
                            .flex_shrink_0()
                            .gap(px(10.0))
                            .items_center()
                            .child(
                                h_dir()
                                    .gap(px(4.0))
                                    .items_center()
                                    .child(kbd_cap_compact("Enter", pal))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh("创建")),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .gap(px(4.0))
                                    .items_center()
                                    .child(kbd_combo_compact(&["Shift", "Enter"], pal))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh("换行")),
                                    ),
                            )
                            .child(
                                h_dir()
                                    .gap(px(4.0))
                                    .items_center()
                                    .child(kbd_cap_compact("Esc", pal))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh("关闭详情")),
                                    ),
                            ),
                    ),
            )
            .when_some(popover_overlay, |root, ov| root.child(ov))
    }
}
