// ─────────────────────────────────────────────────────────────────────────────
// todo/kanban_window.rs — Tools3000 独立宽屏看板工作台 (Tools3000 Kanban)
//
// 拆分结构（严守单文件 <= 2500 行架构棘轮）：
//   - kanban_window.rs   : 状态机、快捷键、顶栏/工具条与底部新建
//   - kanban_board.rs    : 多列泳道、卡片拖拽跨列与列内插位排序
//   - kanban_detail.rs   : 右侧任务详情抽屉（双状态切换、项目切换、截止日、跟进人、步骤、备注）
//   - kanban_popovers.rs : 列菜单 / 卡片右键菜单 / 项目看板菜单 / 目标项目选择器
// ─────────────────────────────────────────────────────────────────────────────

use std::sync::atomic::AtomicU32;
use std::sync::Arc;
use std::time::Duration;

use gpui_kit::component::button::{Button, ButtonVariants as _};
use gpui_kit::component::input::{Input, InputEvent, InputState, TextareaState};
use gpui_kit::component::scroll::ScrollableElement as _;
use gpui_kit::component::tooltip::Tooltip;
use gpui_kit::component::{v_flex, TitleBar};
use gpui_kit::prelude::FluentBuilder as _;
use gpui_kit::{
    div, px, AppContext as _, Context, Entity, FocusHandle, Focusable, FontWeight,
    InteractiveElement as _, IntoElement, MouseButton, MouseDownEvent, MouseMoveEvent,
    MouseUpEvent, ParentElement as _, Render, SharedString, StatefulInteractiveElement as _,
    Styled as _, Subscription, Window,
};
use tools3000_todo_engine::{
    parse_reminder_local_dt, today_iso_date, QuickAddParams, TodoStore, TodoTask, LIST_ALL,
    LIST_GLOBAL_BOARD, LIST_TASKS,
};

use super::detail_pane::{parse_custom_date_ymd, parse_custom_time_hhmm};

use crate::assets_icons::lucide_svg;
use crate::host_router::{push_host_command, HostUiCommand};
use crate::i18n::{self, h_dir};
use crate::ipc_errors::friendly_backend_error;
use crate::theme_bridge::{apply_gpui_theme, hex_alpha, GpuiPalette, SurfaceMaterial};
use crate::ui_primitives::{
    desktop_status_bar, kbd_cap_compact, kbd_combo_compact, pill_shadows, titlebar_clickable,
    tools3000_brand_logo, BTN_H_COMPACT, R_CONTROL,
};
use crate::window_shell::is_own_window_visible_and_unminimized;

pub const KANBAN_WINDOW_TITLE: &str = "Tools3000 Kanban";
pub(super) const KANBAN_DETAIL_WIDTH_DIP: f32 = 340.0;
const EXTERNAL_SYNC_POLL_INTERVAL_MS: u64 = 1200;

pub(super) const KANBAN_STATUS_PALETTE: &[&str] = &[
    "blue", "violet", "amber", "teal", "rose", "green", "slate",
];

pub fn parse_hex_color_u32(raw: &str) -> Option<u32> {
    let trimmed = raw.trim().trim_start_matches('#');
    if trimmed.len() == 6 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        return u32::from_str_radix(trimmed, 16).ok();
    }
    if trimmed.len() == 3 && trimmed.bytes().all(|b| b.is_ascii_hexdigit()) {
        let r = u32::from_str_radix(&trimmed[0..1], 16).ok()?;
        let g = u32::from_str_radix(&trimmed[1..2], 16).ok()?;
        let b = u32::from_str_radix(&trimmed[2..3], 16).ok()?;
        return Some(((r * 17) << 16) | ((g * 17) << 8) | (b * 17));
    }
    None
}

pub fn normalize_custom_hex_color(raw: &str) -> Option<String> {
    parse_hex_color_u32(raw).map(|v| format!("#{:06X}", v))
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
        _ => parse_hex_color_u32(color).unwrap_or(0x2563EB),
    }
}

pub fn status_color_hex_string(color: &str) -> String {
    format!("#{:06X}", status_color_hex(color))
}

/// 看板任务标题强制单行规范化：将粘贴或历史数据中的换行折叠为空格，杜绝多行标题
pub(super) fn sanitize_single_line_title(raw: &str) -> String {
    raw.split(['\r', '\n'])
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .collect::<Vec<_>>()
        .join(" ")
}

pub(super) fn kanban_status_palette_color(index: usize) -> &'static str {
    KANBAN_STATUS_PALETTE[index % KANBAN_STATUS_PALETTE.len()]
}

/// 供 TodoAppView 顶栏复用的轻量「看板」切换按钮（点击直达独立看板工作台窗口）
pub(super) fn render_todo_titlebar_kanban_btn(
    board_id: Option<String>,
    pal: GpuiPalette,
) -> impl IntoElement {
    titlebar_clickable(
        h_dir()
            .id("todo-top-open-kanban")
            .h(crate::typography::spx(BTN_H_COMPACT))
            .px(crate::typography::spx(9.0))
            .rounded(px(R_CONTROL))
            .gap(px(5.0))
            .items_center()
            .cursor_pointer()
            .hover(|s| s.bg(pal.wash_strong)),
    )
    .tooltip(|w, cx| Tooltip::new(i18n::tr_zh("在独立宽屏看板窗口中打开")).build(w, cx))
    .on_click(move |_, _, _| {
        push_host_command(HostUiCommand::ShowKanban {
            board_id: board_id.clone(),
            task_id: None,
        });
    })
    .child(
        lucide_svg("columns-3", 13.5)
            .flex_shrink_0()
            .text_color(pal.text_secondary),
    )
    .child(
        div()
            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
            .font_weight(FontWeight::MEDIUM)
            .text_color(pal.text_primary)
            .whitespace_nowrap()
            .child(i18n::tr_zh("看板")),
    )
}

#[derive(Debug, Clone, PartialEq)]
pub(super) enum KanbanPopover {
    None,
    ColumnMenu {
        board_id: String,
        status_id: String,
        anchor: (f32, f32),
        confirm_delete: bool,
    },
    CardMenu {
        task_id: String,
        anchor: (f32, f32),
        confirm_delete: bool,
    },
    BoardMenu {
        list_id: String,
        anchor: (f32, f32),
        confirm_delete: bool,
    },
    AddTargetProjectMenu {
        anchor: (f32, f32),
    },
    DetailListMenu {
        task_id: String,
        anchor: (f32, f32),
    },
    DetailDueDateCalendar {
        task_id: String,
        anchor: (f32, f32),
        year: i32,
        month: u32,
    },
    NewBoard {
        anchor: (f32, f32),
        color: String,
    },
    EditBoard {
        list_id: String,
        anchor: (f32, f32),
        color: String,
    },
}

#[derive(Debug, Clone, Copy)]
pub(super) struct BoardPanDrag {
    pub(super) start_x: f32,
    pub(super) start_scroll_px: f32,
    pub(super) button: MouseButton,
    pub(super) active: bool,
}

#[derive(Debug, Clone, Copy)]
pub(super) struct BoardHScrollDrag {
    pub(super) grab_offset: f32,
}

pub struct KanbanAppView {
    pub(super) store: TodoStore,
    pub(super) dark: bool,
    pub(super) accent: String,
    pub(super) surface_material: SurfaceMaterial,
    last_locale_code: String,

    /// 当前激活看板：LIST_GLOBAL_BOARD（全局看板）或自定义清单 ID（项目看板）
    pub(super) active_board: String,
    /// 全局看板底部新建栏显式选择的目标项目清单 ID（None 时落入收集箱）
    pub(super) add_target_list_id: Option<String>,
    /// 看板内实时搜索关键词
    pub(super) search_query: String,
    /// 当前选中任务（在右侧展开详情抽屉）
    pub(super) selected_task_id: Option<String>,
    /// 详情抽屉是否需同步输入框内容
    pub(super) detail_sync_dirty: bool,
    /// 详情抽屉二次确认删除
    pub(super) detail_delete_confirm: bool,
    /// 看板列头「+」指定的目标新建列 ID
    pub(super) add_target_status_id: Option<String>,
    /// 状态列原地重命名草稿 (board_id, status_id)
    pub(super) renaming_status: Option<(String, String)>,
    /// 项目看板标签原地重命名草稿 list_id
    pub(super) renaming_board_id: Option<String>,
    /// 浮层菜单
    pub(super) popover: KanbanPopover,
    /// 状态栏反馈文案
    pub(super) status_notice: Option<String>,
    /// 多列看板受控横向滚动偏移（支持画布任意位置左右拖拽平移、中键平移、Shift+滚轮、触摸板横滑与底部横向滚动条）
    pub(super) board_hscroll_px: f32,
    /// 最近一帧看板可横向滚动的最大偏移量（content_w - viewport_w）
    pub(super) board_max_hscroll_px: f32,
    /// 最近一帧看板视口实测宽与左缘
    pub(super) board_viewport_w: Arc<AtomicU32>,
    pub(super) board_viewport_x: Arc<AtomicU32>,
    /// 底部横向滚动条轨道实测宽与左缘
    pub(super) board_htrack_w: Arc<AtomicU32>,
    pub(super) board_htrack_x: Arc<AtomicU32>,
    /// 底部横向滚动条悬停态
    pub(super) board_hscroll_hovered: bool,
    /// 看板画布左右拖拽平移状态
    pub(super) board_pan_drag: Option<BoardPanDrag>,
    /// 底部横向滚动条滑块拖拽状态
    pub(super) board_hscroll_drag: Option<BoardHScrollDrag>,
    /// 当左键落在卡片/按钮/输入框上时记录按压坐标，防止冒泡误启动画布平移（同时不阻塞卡片 on_drag/on_click）
    pub(super) board_pan_blocked_pos: Option<(f32, f32)>,
    /// 画布平移刚结束时抑制同一手势松手触发折叠列展开点击
    pub(super) suppress_next_board_click: bool,

    root_focus: FocusHandle,
    search_input: Entity<InputState>,
    pub(super) new_board_input: Entity<InputState>,
    rename_board_input: Entity<InputState>,
    pub(super) custom_color_input: Entity<InputState>,
    pub(super) new_task_input: Entity<InputState>,
    pub(super) rename_status_input: Entity<InputState>,
    pub(super) detail_title_input: Entity<InputState>,
    pub(super) detail_note_input: Entity<TextareaState>,
    pub(super) detail_assignee_input: Entity<InputState>,
    pub(super) detail_due_date_input: Entity<InputState>,
    pub(super) detail_rem_date_input: Entity<InputState>,
    pub(super) detail_rem_time_input: Entity<InputState>,
    pub(super) detail_step_input: Entity<InputState>,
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
            InputState::new(window, cx).placeholder(i18n::tr_zh("输入项目名称，回车或点击创建..."))
        });
        let rename_board_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh("输入项目名称，回车保存..."))
        });
        let custom_color_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(SharedString::from("#2563EB")));
        let new_task_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh("添加任务到看板（回车创建）"))
        });
        let rename_status_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh("输入状态列名称，回车保存..."))
        });
        let detail_title_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(i18n::tr_zh("任务标题")));
        let detail_note_input = cx.new(|cx| {
            TextareaState::new(window, cx)
                .placeholder(i18n::tr_zh("记录灵感、链接或执行细节..."))
                .soft_wrap(true)
                .auto_grow(3, 12)
        });
        let detail_assignee_input = cx.new(|cx| {
            InputState::new(window, cx).placeholder(i18n::tr_zh("输入姓名或角色，回车确认..."))
        });
        let detail_due_date_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(SharedString::from("YYYY-MM-DD")));
        let detail_rem_date_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(SharedString::from("YYYY-MM-DD")));
        let detail_rem_time_input =
            cx.new(|cx| InputState::new(window, cx).placeholder(SharedString::from("HH:MM")));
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
            |this, _state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.submit_board_editor(window, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &rename_board_input,
            window,
            |this, state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    let name = state.read(cx).value().trim().to_string();
                    this.commit_rename_board(&name, cx);
                    if matches!(ev, InputEvent::PressEnter { .. }) {
                        this.release_input_focus(window, cx);
                    }
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &custom_color_input,
            window,
            |this, _state, ev: &InputEvent, window, cx| match ev {
                InputEvent::Change => {
                    cx.notify();
                }
                InputEvent::PressEnter { .. } => {
                    this.apply_custom_color_from_input(window, cx);
                }
                _ => {}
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
            |this, state, ev: &InputEvent, window, cx| {
                if matches!(
                    ev,
                    InputEvent::PressEnter { .. } | InputEvent::Blur | InputEvent::Change
                ) {
                    let raw = state.read(cx).value().to_string();
                    let cleaned = sanitize_single_line_title(&raw);
                    if raw.contains('\n') || raw.contains('\r') {
                        state.update(cx, |s, cx| s.set_value(cleaned.clone(), window, cx));
                    }
                    if !cleaned.is_empty() {
                        if let Some(tid) = this.selected_task_id.clone() {
                            let unchanged = this
                                .store
                                .get_task(&tid)
                                .map(|t| t.title == cleaned)
                                .unwrap_or(true);
                            if !unchanged {
                                if let Err(e) = this
                                    .store
                                    .update_task_details(&tid, Some(&cleaned), None, None, None)
                                {
                                    this.report_store_error(&e);
                                } else {
                                    this.notify_peer_todo_window();
                                }
                                cx.notify();
                            }
                        }
                    }
                    if matches!(ev, InputEvent::PressEnter { .. }) {
                        this.release_input_focus(window, cx);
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
            |this, _state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. } | InputEvent::Blur) {
                    this.flush_detail_assignee(cx);
                    if matches!(ev, InputEvent::PressEnter { .. }) {
                        this.release_input_focus(window, cx);
                    }
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &detail_due_date_input,
            window,
            |this, _state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.apply_detail_custom_due_date(window, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &detail_rem_date_input,
            window,
            |this, _state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.apply_detail_custom_reminder(window, cx);
                }
            },
        ));
        subs.push(cx.subscribe_in(
            &detail_rem_time_input,
            window,
            |this, _state, ev: &InputEvent, window, cx| {
                if matches!(ev, InputEvent::PressEnter { .. }) {
                    this.apply_detail_custom_reminder(window, cx);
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
                } else if mods.control && !mods.alt && !mods.shift && key.eq_ignore_ascii_case("f")
                {
                    view.search_input.update(cx, |s, cx| s.focus(window, cx));
                    cx.notify();
                    handled = true;
                } else if mods.control && !mods.alt && !mods.shift && key.eq_ignore_ascii_case("n")
                {
                    view.new_task_input.update(cx, |s, cx| s.focus(window, cx));
                    cx.notify();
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
                    } else if view.renaming_board_id.is_some() {
                        view.renaming_board_id = None;
                        view.release_input_focus(window, cx);
                        handled = true;
                    } else if view.is_any_text_input_focused(window, cx) {
                        view.flush_detail_assignee(cx);
                        view.release_input_focus(window, cx);
                        handled = true;
                    } else if view.selected_task_id.is_some() {
                        view.flush_detail_assignee(cx);
                        view.selected_task_id = None;
                        view.detail_delete_confirm = false;
                        cx.notify();
                        handled = true;
                    }
                } else if !view.is_any_text_input_focused(window, cx)
                    && !mods.control
                    && !mods.alt
                    && !mods.shift
                    && key.eq_ignore_ascii_case("delete")
                {
                    if let Some(tid) = view.selected_task_id.clone() {
                        if let Err(e) = view.store.delete_task(&tid) {
                            view.report_store_error(&e);
                        } else {
                            view.selected_task_id = None;
                            view.detail_delete_confirm = false;
                            view.status_notice = Some(i18n::tr_zh_str("已删除任务"));
                            view.notify_peer_todo_window();
                        }
                        cx.notify();
                        handled = true;
                    }
                }
            });
            if handled {
                cx.stop_propagation();
            }
        }));

        // 后台 WAL 监听：与外部 CLI / 备份恢复实时对齐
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
            last_locale_code: i18n::locale_code(),
            active_board,
            add_target_list_id: None,
            search_query: String::new(),
            selected_task_id,
            detail_sync_dirty,
            detail_delete_confirm: false,
            add_target_status_id: None,
            renaming_status: None,
            renaming_board_id: None,
            popover: KanbanPopover::None,
            status_notice: None,
            board_hscroll_px: 0.0,
            board_max_hscroll_px: 0.0,
            board_viewport_w: Arc::new(AtomicU32::new(0.0f32.to_bits())),
            board_viewport_x: Arc::new(AtomicU32::new(0.0f32.to_bits())),
            board_htrack_w: Arc::new(AtomicU32::new(0.0f32.to_bits())),
            board_htrack_x: Arc::new(AtomicU32::new(0.0f32.to_bits())),
            board_hscroll_hovered: false,
            board_pan_drag: None,
            board_hscroll_drag: None,
            board_pan_blocked_pos: None,
            suppress_next_board_click: false,
            root_focus,
            search_input,
            new_board_input,
            rename_board_input,
            custom_color_input,
            new_task_input,
            rename_status_input,
            detail_title_input,
            detail_note_input,
            detail_assignee_input,
            detail_due_date_input,
            detail_rem_date_input,
            detail_rem_time_input,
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

    pub(super) fn notify_peer_todo_window(&self) {
        push_host_command(HostUiCommand::SyncPeerTodoWindow { from_kanban: true });
    }

    pub(super) fn release_input_focus(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        window.focus(&self.root_focus, cx);
        cx.notify();
    }

    fn is_any_text_input_focused(&self, window: &Window, cx: &Context<Self>) -> bool {
        self.search_input.focus_handle(cx).is_focused(window)
            || self.new_board_input.focus_handle(cx).is_focused(window)
            || self.rename_board_input.focus_handle(cx).is_focused(window)
            || self.custom_color_input.focus_handle(cx).is_focused(window)
            || self.new_task_input.focus_handle(cx).is_focused(window)
            || self.rename_status_input.focus_handle(cx).is_focused(window)
            || self.detail_title_input.focus_handle(cx).is_focused(window)
            || self.detail_note_input.focus_handle(cx).is_focused(window)
            || self.detail_assignee_input.focus_handle(cx).is_focused(window)
            || self.detail_due_date_input.focus_handle(cx).is_focused(window)
            || self.detail_rem_date_input.focus_handle(cx).is_focused(window)
            || self.detail_rem_time_input.focus_handle(cx).is_focused(window)
            || self.detail_step_input.focus_handle(cx).is_focused(window)
    }

    fn refresh_input_placeholders(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        self.search_input.update(cx, |s, cx| {
            s.set_placeholder(i18n::tr_zh("在当前看板中搜索任务..."), window, cx);
        });
        self.new_board_input.update(cx, |s, cx| {
            s.set_placeholder(i18n::tr_zh("输入项目名称，回车或点击创建..."), window, cx);
        });
        self.rename_board_input.update(cx, |s, cx| {
            s.set_placeholder(i18n::tr_zh("输入项目名称，回车保存..."), window, cx);
        });
        self.new_task_input.update(cx, |s, cx| {
            s.set_placeholder(i18n::tr_zh("添加任务到看板（回车创建）"), window, cx);
        });
        self.rename_status_input.update(cx, |s, cx| {
            s.set_placeholder(i18n::tr_zh("输入状态列名称，回车保存..."), window, cx);
        });
        self.detail_title_input.update(cx, |s, cx| {
            s.set_placeholder(i18n::tr_zh("任务标题"), window, cx);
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

    pub(super) fn report_store_error(&mut self, err: &str) {
        let friendly = friendly_backend_error(err);
        self.status_notice = Some(if friendly == err.trim() {
            i18n::tr_zh_str("保存失败")
        } else {
            friendly
        });
    }

    pub(super) fn flush_detail_assignee(&mut self, cx: &mut Context<Self>) {
        let Some(tid) = self.selected_task_id.clone() else {
            return;
        };
        let name = self.detail_assignee_input.read(cx).value().trim().to_string();
        let unchanged = self
            .store
            .get_task(&tid)
            .map(|t| t.assignee.trim() == name)
            .unwrap_or(true);
        if !unchanged {
            match self.store.set_task_assignee(&tid, &name) {
                Ok(_) => {
                    self.notify_peer_todo_window();
                    self.status_notice = Some(if name.is_empty() {
                        i18n::tr_zh_str("已清除跟进人")
                    } else {
                        i18n::tr_zh_fmt_str(
                            "已指派跟进人：{{name}}",
                            &[("name", name.as_str())],
                        )
                    });
                }
                Err(e) => self.report_store_error(&e),
            }
        }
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
            self.reset_board_hscroll();
        }
        if let Some(target_id) = self.add_target_list_id.as_deref() {
            if target_id != LIST_TASKS
                && !self
                    .store
                    .database()
                    .lists
                    .iter()
                    .any(|l| l.id == target_id)
            {
                self.add_target_list_id = None;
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
        if let Some(bid) = self.renaming_board_id.clone() {
            if !self.store.database().lists.iter().any(|l| l.id == bid) {
                self.renaming_board_id = None;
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
                    self.renaming_board_id = None;
                    self.popover = KanbanPopover::None;
                    self.reset_board_hscroll();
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

    pub(super) fn select_task(
        &mut self,
        task_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        if self.selected_task_id.as_deref() != Some(task_id) {
            self.flush_detail_assignee(cx);
            self.detail_step_input
                .update(cx, |s, cx| s.set_value("", window, cx));
        }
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
        let single_line_title = sanitize_single_line_title(&task.title);
        self.detail_title_input.update(cx, |s, cx| {
            if s.value() != single_line_title {
                s.set_value(single_line_title.clone(), window, cx);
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
        let due_val = task.due_date.trim().to_string();
        self.detail_due_date_input.update(cx, |s, cx| {
            if s.value() != due_val {
                s.set_value(due_val.clone(), window, cx);
            }
        });
        let (rem_date_val, rem_time_val) = if let Some(dt) = parse_reminder_local_dt(&task.reminder_at) {
            (
                dt.format("%Y-%m-%d").to_string(),
                dt.format("%H:%M").to_string(),
            )
        } else {
            let fallback_date = if !task.due_date.trim().is_empty() {
                task.due_date.trim().to_string()
            } else {
                today_iso_date()
            };
            (fallback_date, "09:00".to_string())
        };
        self.detail_rem_date_input.update(cx, |s, cx| {
            if s.value() != rem_date_val {
                s.set_value(rem_date_val.clone(), window, cx);
            }
        });
        self.detail_rem_time_input.update(cx, |s, cx| {
            if s.value() != rem_time_val {
                s.set_value(rem_time_val.clone(), window, cx);
            }
        });
    }

    pub(super) fn apply_detail_custom_due_date(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tid) = self.selected_task_id.clone() else {
            return;
        };
        let raw = self.detail_due_date_input.read(cx).value().trim().to_string();
        if raw.is_empty() {
            if let Err(e) = self
                .store
                .update_task_details(&tid, None, None, Some(""), None)
            {
                self.report_store_error(&e);
            } else {
                self.notify_peer_todo_window();
            }
            self.release_input_focus(window, cx);
            return;
        }
        let Some(date) = parse_custom_date_ymd(&raw) else {
            self.status_notice = Some(i18n::tr_zh_str("日期格式无效，请输入 YYYY-MM-DD"));
            cx.notify();
            return;
        };
        let formatted = date.format("%Y-%m-%d").to_string();
        if let Err(e) = self
            .store
            .update_task_details(&tid, None, None, Some(&formatted), None)
        {
            self.report_store_error(&e);
        } else {
            self.detail_due_date_input
                .update(cx, |s, cx| s.set_value(formatted.clone(), window, cx));
            self.status_notice = Some(i18n::tr_zh_fmt_str(
                "已设定截止日期：{{date}}",
                &[("date", formatted.as_str())],
            ));
            self.notify_peer_todo_window();
        }
        self.release_input_focus(window, cx);
    }

    pub(super) fn apply_detail_custom_reminder(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(tid) = self.selected_task_id.clone() else {
            return;
        };
        let raw_date = self.detail_rem_date_input.read(cx).value().to_string();
        let raw_time = self.detail_rem_time_input.read(cx).value().to_string();
        let Some(date) = parse_custom_date_ymd(&raw_date) else {
            self.status_notice = Some(i18n::tr_zh_str("日期格式无效，请输入 YYYY-MM-DD"));
            cx.notify();
            return;
        };
        let Some((hour, minute)) = parse_custom_time_hhmm(&raw_time) else {
            self.status_notice =
                Some(i18n::tr_zh_str("时间格式无效，请输入 HH:MM（如 22:30）"));
            cx.notify();
            return;
        };
        let date_str = date.format("%Y-%m-%d").to_string();
        let time_str = format!("{:02}:{:02}", hour, minute);
        let formatted = format!("{date_str} {time_str}");
        if let Err(e) = self.store.set_task_reminder(&tid, &formatted) {
            self.report_store_error(&e);
        } else {
            self.detail_rem_date_input
                .update(cx, |s, cx| s.set_value(date_str, window, cx));
            self.detail_rem_time_input
                .update(cx, |s, cx| s.set_value(time_str, window, cx));
            self.status_notice = Some(i18n::tr_zh_fmt_str(
                "已设定提醒：{{time}}",
                &[("time", formatted.as_str())],
            ));
            self.notify_peer_todo_window();
        }
        self.release_input_focus(window, cx);
    }

    pub(super) fn resolve_list_display_name(&self, list_id: &str) -> String {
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

    pub(super) fn resolve_effective_add_list_id(&self) -> String {
        if self.active_board != LIST_GLOBAL_BOARD {
            return self.active_board.clone();
        }
        self.add_target_list_id
            .clone()
            .unwrap_or_else(|| LIST_TASKS.to_string())
    }

    fn add_new_task(&mut self, raw: &str) -> bool {
        let normalized_title = sanitize_single_line_title(raw);
        if normalized_title.is_empty() {
            return false;
        }
        let list_id = self.resolve_effective_add_list_id();
        let params = QuickAddParams {
            title: normalized_title,
            list_id,
            in_my_day: false,
            important: false,
            due_date: String::new(),
            reminder_at: String::new(),
            assignee: String::new(),
            note: String::new(),
            attached_path: String::new(),
            source_app: "Tools3000 Kanban".to_string(),
            ..Default::default()
        };
        match self.store.add_task(params) {
            Ok(task) => {
                let target_status = self.add_target_status_id.take().or_else(|| {
                    self.store
                        .board_statuses(&self.active_board)
                        .into_iter()
                        .next()
                        .map(|s| s.id)
                });
                if let Some(target_status) = target_status {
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

    pub(super) fn apply_kanban_drop(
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

    pub(super) fn apply_kanban_reorder_before(
        &mut self,
        dragged_task_id: &str,
        before_task_id: &str,
        board_id: &str,
        status_id: &str,
        cx: &mut Context<Self>,
    ) {
        if dragged_task_id == before_task_id {
            return;
        }
        match self
            .store
            .reorder_task_before(dragged_task_id, before_task_id, board_id, status_id)
        {
            Ok(Some(_)) => {
                self.popover = KanbanPopover::None;
                self.notify_peer_todo_window();
            }
            Ok(None) => {}
            Err(e) => self.report_store_error(&e),
        }
        cx.notify();
    }

    pub(super) fn begin_rename_status(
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
        self.renaming_board_id = None;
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

    pub(super) fn begin_rename_board(
        &mut self,
        list_id: &str,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cur_name = self
            .store
            .database()
            .lists
            .iter()
            .find(|l| l.id == list_id)
            .map(|l| l.name.clone())
            .unwrap_or_default();
        self.popover = KanbanPopover::None;
        self.renaming_status = None;
        self.renaming_board_id = Some(list_id.to_string());
        self.rename_board_input.update(cx, |s, cx| {
            s.set_value(cur_name, window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    fn commit_rename_board(&mut self, new_name: &str, cx: &mut Context<Self>) {
        let Some(list_id) = self.renaming_board_id.take() else {
            return;
        };
        let clean = new_name.trim();
        if !clean.is_empty() {
            if let Err(e) = self.store.rename_list(&list_id, clean) {
                self.report_store_error(&e);
            } else {
                self.notify_peer_todo_window();
            }
        }
        cx.notify();
    }

    pub(super) fn popover_anchor(&self) -> Option<(f32, f32)> {
        match &self.popover {
            KanbanPopover::ColumnMenu { anchor, .. }
            | KanbanPopover::CardMenu { anchor, .. }
            | KanbanPopover::BoardMenu { anchor, .. }
            | KanbanPopover::AddTargetProjectMenu { anchor }
            | KanbanPopover::DetailListMenu { anchor, .. }
            | KanbanPopover::DetailDueDateCalendar { anchor, .. }
            | KanbanPopover::NewBoard { anchor, .. }
            | KanbanPopover::EditBoard { anchor, .. } => Some(*anchor),
            KanbanPopover::None => None,
        }
    }

    pub(super) fn open_column_menu(
        &mut self,
        board_id: String,
        status_id: String,
        anchor: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cur_hex = self
            .store
            .board_statuses(&board_id)
            .into_iter()
            .find(|s| s.id == status_id)
            .map(|s| status_color_hex_string(&s.color))
            .unwrap_or_else(|| "#2563EB".to_string());
        self.custom_color_input
            .update(cx, |s, cx| s.set_value(cur_hex, window, cx));
        self.popover = KanbanPopover::ColumnMenu {
            board_id,
            status_id,
            anchor,
            confirm_delete: false,
        };
        self.release_input_focus(window, cx);
    }

    pub(super) fn open_board_menu(
        &mut self,
        list_id: String,
        anchor: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let cur_hex = self
            .store
            .database()
            .lists
            .iter()
            .find(|l| l.id == list_id)
            .map(|l| status_color_hex_string(&l.color))
            .unwrap_or_else(|| "#2563EB".to_string());
        self.custom_color_input
            .update(cx, |s, cx| s.set_value(cur_hex, window, cx));
        self.popover = KanbanPopover::BoardMenu {
            list_id,
            anchor,
            confirm_delete: false,
        };
        self.release_input_focus(window, cx);
    }

    pub(super) fn open_new_board_popover(
        &mut self,
        anchor: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let next_color =
            kanban_status_palette_color(self.store.database().lists.len()).to_string();
        let next_hex = status_color_hex_string(&next_color);
        self.renaming_board_id = None;
        self.renaming_status = None;
        self.popover = KanbanPopover::NewBoard {
            anchor,
            color: next_color,
        };
        self.custom_color_input
            .update(cx, |s, cx| s.set_value(next_hex, window, cx));
        self.new_board_input.update(cx, |s, cx| {
            s.set_value("", window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn open_edit_board_popover(
        &mut self,
        list_id: &str,
        anchor: (f32, f32),
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let Some(list) = self
            .store
            .database()
            .lists
            .iter()
            .find(|l| l.id == list_id)
            .cloned()
        else {
            return;
        };
        let cur_hex = status_color_hex_string(&list.color);
        self.renaming_board_id = None;
        self.renaming_status = None;
        self.popover = KanbanPopover::EditBoard {
            list_id: list.id,
            anchor,
            color: list.color,
        };
        self.custom_color_input
            .update(cx, |s, cx| s.set_value(cur_hex, window, cx));
        self.new_board_input.update(cx, |s, cx| {
            s.set_value(list.name, window, cx);
            s.focus(window, cx);
        });
        cx.notify();
    }

    pub(super) fn apply_custom_color_from_input(
        &mut self,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) {
        let raw = self.custom_color_input.read(cx).value().to_string();
        let Some(hex) = normalize_custom_hex_color(&raw) else {
            self.status_notice = Some(i18n::tr_zh_str("请输入有效十六进制色值（如 #FF6B6B）"));
            cx.notify();
            return;
        };
        match self.popover.clone() {
            KanbanPopover::ColumnMenu {
                board_id,
                status_id,
                ..
            } => {
                if let Err(e) = self
                    .store
                    .set_kanban_status_color(&board_id, &status_id, &hex)
                {
                    self.report_store_error(&e);
                } else {
                    self.notify_peer_todo_window();
                }
                self.popover = KanbanPopover::None;
                self.release_input_focus(window, cx);
            }
            KanbanPopover::BoardMenu { list_id, .. } => {
                if let Err(e) = self.store.set_list_color(&list_id, &hex) {
                    self.report_store_error(&e);
                } else {
                    self.notify_peer_todo_window();
                }
                self.popover = KanbanPopover::None;
                self.release_input_focus(window, cx);
            }
            KanbanPopover::NewBoard { anchor, .. } => {
                self.popover = KanbanPopover::NewBoard {
                    anchor,
                    color: hex.clone(),
                };
                self.custom_color_input
                    .update(cx, |s, cx| s.set_value(hex, window, cx));
                cx.notify();
            }
            KanbanPopover::EditBoard {
                list_id, anchor, ..
            } => {
                self.popover = KanbanPopover::EditBoard {
                    list_id,
                    anchor,
                    color: hex.clone(),
                };
                self.custom_color_input
                    .update(cx, |s, cx| s.set_value(hex, window, cx));
                cx.notify();
            }
            _ => {}
        }
    }

    pub(super) fn submit_board_editor(&mut self, window: &mut Window, cx: &mut Context<Self>) {
        let name = self.new_board_input.read(cx).value().trim().to_string();
        if name.is_empty() {
            self.status_notice = Some(i18n::tr_zh_str("请输入项目名称"));
            cx.notify();
            return;
        }
        let base_color = match &self.popover {
            KanbanPopover::NewBoard { color, .. } | KanbanPopover::EditBoard { color, .. }
                if !color.trim().is_empty() =>
            {
                color.clone()
            }
            _ => "blue".to_string(),
        };
        let color = match normalize_custom_hex_color(&self.custom_color_input.read(cx).value()) {
            Some(typed_hex)
                if !typed_hex.eq_ignore_ascii_case(&status_color_hex_string(&base_color)) =>
            {
                typed_hex
            }
            _ => base_color,
        };
        match self.popover.clone() {
            KanbanPopover::EditBoard { list_id, .. } => {
                let mut ok = true;
                if let Err(e) = self.store.rename_list(&list_id, &name) {
                    self.report_store_error(&e);
                    ok = false;
                }
                if ok {
                    if let Err(e) = self.store.set_list_color(&list_id, &color) {
                        self.report_store_error(&e);
                        ok = false;
                    }
                }
                if ok {
                    self.popover = KanbanPopover::None;
                    self.status_notice = Some(i18n::tr_zh_fmt_str(
                        "已更新项目看板「{{name}}」",
                        &[("name", name.as_str())],
                    ));
                    self.new_board_input
                        .update(cx, |s, cx| s.set_value("", window, cx));
                    self.notify_peer_todo_window();
                    self.release_input_focus(window, cx);
                }
            }
            _ => match self.store.create_list(&name, &color, "list") {
                Ok(list) => {
                    self.active_board = list.id;
                    self.add_target_status_id = None;
                    self.popover = KanbanPopover::None;
                    self.reset_board_hscroll();
                    self.status_notice = Some(i18n::tr_zh_fmt_str(
                        "已新建项目看板「{{name}}」",
                        &[("name", name.as_str())],
                    ));
                    self.new_board_input
                        .update(cx, |s, cx| s.set_value("", window, cx));
                    self.notify_peer_todo_window();
                    self.release_input_focus(window, cx);
                }
                Err(e) => self.report_store_error(&e),
            },
        }
        cx.notify();
    }

    fn render_board_sidebar(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        let is_global = self.active_board == LIST_GLOBAL_BOARD;
        let counts = self.store.smart_counts();
        let lists = self.store.database().lists.clone();
        let rtl = i18n::is_rtl();

        v_flex()
            .id("kb-left-sidebar")
            .w(px(216.0))
            .flex_shrink_0()
            .h_full()
            .min_h_0()
            .bg(pal.sidebar_bg)
            .when(!rtl, |d| d.border_r_1().border_color(pal.border_hairline))
            .when(rtl, |d| d.border_l_1().border_color(pal.border_hairline))
            // 1. 顶部全局看板入口
            .child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(10.0))
                    .pt(px(10.0))
                    .pb(px(8.0))
                    .child(
                        h_dir()
                            .id("kb-tab-global")
                            .w_full()
                            .h(px(34.0))
                            .px(px(10.0))
                            .gap(px(8.0))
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
                                gpui_kit::transparent_black()
                            })
                            .hover(|s| s.bg(pal.wash_strong))
                            .on_click(cx.listener(|this, _, _, cx| {
                                if this.active_board != LIST_GLOBAL_BOARD {
                                    this.active_board = LIST_GLOBAL_BOARD.to_string();
                                    this.add_target_status_id = None;
                                    this.renaming_status = None;
                                    this.popover = KanbanPopover::None;
                                    this.reset_board_hscroll();
                                    cx.notify();
                                }
                            }))
                            .child(lucide_svg("columns-3", 14.0).flex_shrink_0().text_color(
                                if is_global {
                                    pal.accent_text
                                } else {
                                    pal.text_secondary
                                },
                            ))
                            .child(
                                div()
                                    .flex_1()
                                    .min_w_0()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_BODY,
                                    ))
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
                                    .truncate()
                                    .child(i18n::tr_zh("全局看板")),
                            )
                            .child(
                                div()
                                    .flex_shrink_0()
                                    .px(px(6.0))
                                    .py(px(1.0))
                                    .rounded(px(99.0))
                                    .bg(pal.control_track)
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_secondary)
                                    .child(counts.all_active.to_string()),
                            ),
                    ),
            )
            .child(div().mx(px(12.0)).h(px(1.0)).bg(pal.divider).flex_shrink_0())
            // 2. 项目看板分组标题
            .child(
                h_dir()
                    .w_full()
                    .flex_shrink_0()
                    .px(px(14.0))
                    .pt(px(10.0))
                    .pb(px(5.0))
                    .items_center()
                    .justify_between()
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::SEMIBOLD)
                            .text_color(pal.text_muted)
                            .child(i18n::tr_zh("项目看板")),
                    )
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(lists.len().to_string()),
                    ),
            )
            // 3. 可滚动项目列表菜单
            .child(
                div()
                    .id("kb-project-list-scroll")
                    .flex_1()
                    .min_h_0()
                    .w_full()
                    .overflow_y_scrollbar()
                    .child(
                        v_flex()
                            .w_full()
                            .px(px(10.0))
                            .pb(px(8.0))
                            .gap(px(3.0))
                            .when(lists.is_empty(), |col| {
                                col.child(
                                    div()
                                        .w_full()
                                        .px(px(8.0))
                                        .py(px(16.0))
                                        .text_center()
                                        .text_size(crate::typography::fpx(
                                            crate::typography::TYPE_CAPTION,
                                        ))
                                        .font_weight(FontWeight::MEDIUM)
                                        .text_color(pal.text_muted)
                                        .child(i18n::tr_zh("暂无项目看板")),
                                )
                            })
                            .children(lists.into_iter().map(|list| {
                                let active = self.active_board == list.id;
                                let is_renaming =
                                    self.renaming_board_id.as_deref() == Some(list.id.as_str());
                                let active_cnt = self.store.active_count_for_list(&list.id);
                                let dot_hex = status_color_hex(&list.color);
                                let lid_open = list.id.clone();
                                let lid_dbl = list.id.clone();
                                let lid_ctx = list.id.clone();
                                let lid_menu = list.id.clone();

                                if is_renaming {
                                    return h_dir()
                                        .id(SharedString::from(format!("kb-tab-ren-{}", list.id)))
                                        .w_full()
                                        .h(px(34.0))
                                        .px(px(10.0))
                                        .gap(px(8.0))
                                        .rounded(px(R_CONTROL))
                                        .items_center()
                                        .bg(pal.window_bg)
                                        .border_1()
                                        .border_color(pal.accent)
                                        .child(
                                            div()
                                                .size(px(8.0))
                                                .flex_shrink_0()
                                                .rounded(px(99.0))
                                                .bg(hex_alpha(dot_hex, 0xFF)),
                                        )
                                        .child(
                                            div()
                                                .flex_1()
                                                .min_w_0()
                                                .child(
                                                    Input::new(&self.rename_board_input)
                                                        .appearance(false),
                                                ),
                                        )
                                        .into_any_element();
                                }

                                h_dir()
                                    .id(SharedString::from(format!("kb-tab-{}", list.id)))
                                    .w_full()
                                    .h(px(34.0))
                                    .px(px(10.0))
                                    .gap(px(8.0))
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
                                        gpui_kit::transparent_black()
                                    })
                                    .hover(|s| s.bg(pal.wash_strong))
                                    .on_mouse_down(
                                        MouseButton::Left,
                                        cx.listener(
                                            move |this, ev: &MouseDownEvent, window, cx| {
                                                if ev.click_count >= 2 {
                                                    cx.stop_propagation();
                                                    let ax: f32 = ev.position.x.into();
                                                    let ay: f32 = ev.position.y.into();
                                                    this.open_edit_board_popover(
                                                        &lid_dbl,
                                                        (ax, ay),
                                                        window,
                                                        cx,
                                                    );
                                                }
                                            },
                                        ),
                                    )
                                    .on_mouse_down(
                                        MouseButton::Right,
                                        cx.listener(
                                            move |this, ev: &MouseDownEvent, window, cx| {
                                                cx.stop_propagation();
                                                let ax: f32 = ev.position.x.into();
                                                let ay: f32 = ev.position.y.into();
                                                this.open_board_menu(
                                                    lid_ctx.clone(),
                                                    (ax, ay),
                                                    window,
                                                    cx,
                                                );
                                            },
                                        ),
                                    )
                                    .on_click(cx.listener(move |this, _, _, cx| {
                                        if this.active_board != lid_open
                                            && !matches!(this.popover, KanbanPopover::EditBoard { .. })
                                        {
                                            this.active_board = lid_open.clone();
                                            this.add_target_status_id = None;
                                            this.renaming_status = None;
                                            this.popover = KanbanPopover::None;
                                            this.reset_board_hscroll();
                                            cx.notify();
                                        }
                                    }))
                                    .child(
                                        div()
                                            .size(px(8.0))
                                            .flex_shrink_0()
                                            .rounded(px(99.0))
                                            .bg(hex_alpha(dot_hex, 0xFF)),
                                    )
                                    .child(
                                        div()
                                            .flex_1()
                                            .min_w_0()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_BODY,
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
                                                .flex_shrink_0()
                                                .px(px(6.0))
                                                .py(px(1.0))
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
                                    .child(
                                        div()
                                            .id(SharedString::from(format!(
                                                "kb-tab-menu-{}",
                                                list.id
                                            )))
                                            .size(px(22.0))
                                            .flex_shrink_0()
                                            .rounded(px(5.0))
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .cursor_pointer()
                                            .hover(|s| s.bg(pal.control_track))
                                            .tooltip(|w, cx| {
                                                Tooltip::new(i18n::tr_zh("项目看板选项"))
                                                    .build(w, cx)
                                            })
                                            .on_mouse_down(
                                                MouseButton::Left,
                                                cx.listener(
                                                    move |this, ev: &MouseDownEvent, window, cx| {
                                                        cx.stop_propagation();
                                                        let ax: f32 = ev.position.x.into();
                                                        let ay: f32 = ev.position.y.into();
                                                        this.open_board_menu(
                                                            lid_menu.clone(),
                                                            (ax, ay),
                                                            window,
                                                            cx,
                                                        );
                                                    },
                                                ),
                                            )
                                            .child(lucide_svg("ellipsis", 13.0).text_color(
                                                if active {
                                                    pal.accent_text
                                                } else {
                                                    pal.text_muted
                                                },
                                            )),
                                    )
                                    .into_any_element()
                            })),
                    ),
            )
            // 4. 底部「+ 新建项目」按钮（点击弹出轻量浮层：名称 + 7 色选色 + 回车/按钮双确认）
            .child(
                div()
                    .w_full()
                    .flex_shrink_0()
                    .p(px(10.0))
                    .border_t_1()
                    .border_color(pal.divider)
                    .child(
                        h_dir()
                            .id("kb-sidebar-new-project")
                            .w_full()
                            .h(px(34.0))
                            .px(px(10.0))
                            .gap(px(7.0))
                            .rounded(px(R_CONTROL))
                            .items_center()
                            .justify_center()
                            .cursor_pointer()
                            .bg(pal.window_bg)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .hover(|s| s.bg(pal.wash_strong).border_color(pal.accent))
                            .on_mouse_down(
                                MouseButton::Left,
                                cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                                    cx.stop_propagation();
                                    let ax: f32 = ev.position.x.into();
                                    let ay: f32 = ev.position.y.into();
                                    this.open_new_board_popover((ax, ay), window, cx);
                                }),
                            )
                            .child(lucide_svg("folder-plus", 14.0).text_color(pal.accent_text))
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .whitespace_nowrap()
                                    .child(i18n::tr_zh("新建项目")),
                            ),
                    ),
            )
    }

    fn render_toolbar(&self, pal: GpuiPalette, cx: &mut Context<Self>) -> impl IntoElement {
        h_dir()
            .w_full()
            .flex_shrink_0()
            .px(px(16.0))
            .py(px(8.0))
            .items_center()
            .child(
                h_dir()
                    .w(px(320.0))
                    .max_w_full()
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
    }

    pub(super) fn query_board_tasks(&self) -> Vec<TodoTask> {
        let is_global = self.active_board == LIST_GLOBAL_BOARD;
        let q = self.search_query.trim();
        let mut tasks = self.store.query_tasks(LIST_ALL, q);
        if !is_global {
            // 项目看板内搜索严格限定在当前项目清单内，避免串出其他项目任务
            tasks.retain(|t| t.list_id == self.active_board);
        }
        tasks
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
            let list_id = self.resolve_effective_add_list_id();
            Some(self.resolve_list_display_name(&list_id))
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
                                .id("kb-add-target-project-btn")
                                .flex_shrink_0()
                                .gap(px(4.0))
                                .px(px(8.0))
                                .py(px(2.5))
                                .rounded(px(99.0))
                                .bg(pal.control_track)
                                .border_1()
                                .border_color(pal.border_hairline)
                                .items_center()
                                .cursor_pointer()
                                .hover(|s| s.bg(pal.wash_strong))
                                .tooltip(|w, cx| {
                                    Tooltip::new(i18n::tr_zh("点击选择新建任务归属项目"))
                                        .build(w, cx)
                                })
                                .on_mouse_down(
                                    MouseButton::Left,
                                    cx.listener(|this, ev: &MouseDownEvent, window, cx| {
                                        cx.stop_propagation();
                                        let ax: f32 = ev.position.x.into();
                                        let ay: f32 = ev.position.y.into();
                                        this.popover = KanbanPopover::AddTargetProjectMenu {
                                            anchor: (ax, ay),
                                        };
                                        this.release_input_focus(window, cx);
                                    }),
                                )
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
                                )
                                .child(
                                    lucide_svg("chevron-down", 10.5).text_color(pal.text_muted),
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
                            .child(Input::new(&self.new_task_input).appearance(false)),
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
}

impl Render for KanbanAppView {
    fn render(&mut self, window: &mut Window, cx: &mut Context<Self>) -> impl IntoElement {
        crate::theme_bridge::sync_window_rem_size(window);
        let cur_locale = i18n::locale_code();
        if self.last_locale_code != cur_locale {
            self.last_locale_code = cur_locale;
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

        let board_columns = self.render_board_columns(pal, cx);
        let detail_drawer = self.render_detail_drawer(pal, cx);
        let board_drag_scrim = self.render_board_drag_scrim(cx);
        let popover_overlay = self.render_popover_overlay(window, pal, cx);

        v_flex()
            .id("kanban-app-root")
            .track_focus(&self.root_focus)
            .relative()
            .size_full()
            .bg(pal.window_bg)
            .text_color(pal.text_primary)
            .on_mouse_move(cx.listener(|this, ev: &MouseMoveEvent, _, cx| {
                this.handle_board_mouse_move(ev, cx);
            }))
            .on_mouse_up(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.finish_board_pointer_drag(Some(MouseButton::Left), cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Left,
                cx.listener(|this, _, _, cx| {
                    this.finish_board_pointer_drag(Some(MouseButton::Left), cx);
                }),
            )
            .on_mouse_up(
                MouseButton::Middle,
                cx.listener(|this, _, _, cx| {
                    this.finish_board_pointer_drag(Some(MouseButton::Middle), cx);
                }),
            )
            .on_mouse_up_out(
                MouseButton::Middle,
                cx.listener(|this, _, _, cx| {
                    this.finish_board_pointer_drag(Some(MouseButton::Middle), cx);
                }),
            )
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
            // 2. 主体区：左侧项目列表菜单 + 右侧（搜索工具条 + 多列泳道 + 底部快速新建）+ 右侧详情抽屉
            .child(
                h_dir()
                    .flex_1()
                    .min_h_0()
                    .min_w_0()
                    .w_full()
                    .overflow_hidden()
                    .child(self.render_board_sidebar(pal, cx))
                    .child(
                        v_flex()
                            .flex_1()
                            .min_h_0()
                            .min_w_0()
                            .h_full()
                            .overflow_hidden()
                            .child(self.render_toolbar(pal, cx))
                            .child(board_columns)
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
                                    .child(kbd_combo_compact("Ctrl+F", pal))
                                    .child(
                                        div()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::tr_zh("搜索")),
                                    ),
                            )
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
            .when_some(board_drag_scrim, |root, scrim| root.child(scrim))
            .when_some(popover_overlay, |root, ov| root.child(ov))
    }
}
