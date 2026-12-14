// ─────────────────────────────────────────────────────────────────────────────
// main.rs — Tools3000_GpuiHost.exe 统一单进程多窗 GPUI 0.3.0 + GPUI Kit 宿主
//
// 架构亮点：
//   - 单二进制共享唯一一份 GPUI 0.3.0 + GPUI Kit 引擎（0 重复链接体积）；
//   - 统一承载 5 大用户界面：设置中心 / 全局秒搜 / 待办清单 / 原生托盘菜单 / 超级面板；
//   - 复合资产源 Tools3000Assets 静态内嵌 83 枚官方 Lucide 24x24 矢量 SVG；
//   - 启动前自动运行 DXGI / VM / RDP / WARP 探针，虚拟机与无独显环境自动安全回退；
//   - 单例窗口激活复用（不重复弹窗），完整支持原生 Windows 8 向缩放与 Aero Snap；
//   - 支持两种模式：
//       1. 宿主全双工托管模式 (--c2h <pipe> --h2c <pipe> --parent-pid <pid>)；
//       2. 独立直开/验证模式 (--standalone=settings|search|todo|tray|superpanel|all 或 --probe-diagnostics)。
// ─────────────────────────────────────────────────────────────────────────────

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod assets_icons;
mod host_router;
mod theme_bridge;
mod ui_primitives;
mod views;
mod window_shell;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity, QuitMode, WindowId};
use serde_json::{json, Value};

use crate::assets_icons::Tools3000Assets;
use crate::host_router::{
    init_command_channel, try_connect_parent_pipe, HostUiCommand, TrayAnchorSpec,
};
use crate::theme_bridge::{
    apply_gpui_theme, current_surface_material, detect_system_dark_mode, normalize_accent_id,
    register_bundled_fonts, set_current_surface_material, SurfaceMaterial,
};
use crate::views::search_view::SearchAppView;
use crate::views::settings_view::SettingsAppView;
use crate::views::superpanel_view::{SuperPanelView, SUPERPANEL_WINDOW_TITLE};
use crate::views::todo::reminder_popup::{
    ReminderCardPayload, TodoReminderView, REMINDER_HEIGHT_DIP, REMINDER_WIDTH_DIP,
    REMINDER_WINDOW_TITLE,
};
use crate::views::todo::{TodoAppView, TODO_WINDOW_TITLE};
use crate::views::tray_view::{
    TrayMenuView, TRAY_DEFAULT_HEIGHT_DIP, TRAY_DEFAULT_WIDTH_DIP, TRAY_WINDOW_TITLE,
};
use crate::window_shell::{
    build_app_window_options, build_floating_popup_options, build_search_window_options,
    configure_gpu_fallback_before_app_start, current_working_set_mb, hide_own_window_by_title,
    is_own_window_visible, place_and_focus_popup_window, place_bottom_right_toast_window,
    reveal_and_focus_own_window, sync_own_window_backdrop_by_title, GpuiHostDiagnostics,
};

const TITLE_SETTINGS: &str = "Tools3000 设置中心";
const TITLE_SEARCH: &str = "Tools3000 全局秒搜";
const TITLE_TODO: &str = TODO_WINDOW_TITLE;

const TRAY_WIDTH_DIP: f32 = TRAY_DEFAULT_WIDTH_DIP;
const TRAY_HEIGHT_DIP: f32 = TRAY_DEFAULT_HEIGHT_DIP;
const SUPERPANEL_WIDTH_DIP: f32 = 392.0;
const SUPERPANEL_HEIGHT_DIP: f32 = 430.0;

fn parse_flag_value(prefix: &str) -> Option<String> {
    let args: Vec<String> = std::env::args().collect();
    let eq_prefix = format!("{prefix}=");
    for (i, arg) in args.iter().enumerate() {
        if let Some(val) = arg.strip_prefix(&eq_prefix) {
            return Some(val.to_string());
        }
        if arg == prefix {
            return args.get(i + 1).cloned();
        }
    }
    None
}

fn parse_standalone_mode() -> Option<String> {
    parse_flag_value("--standalone").map(|s| s.to_ascii_lowercase())
}

fn has_flag(flag: &str) -> bool {
    std::env::args().any(|a| a == flag)
}

#[derive(Default)]
struct OpenWindows {
    settings: Option<(AnyWindowHandle, Entity<SettingsAppView>)>,
    search: Option<(AnyWindowHandle, Entity<SearchAppView>)>,
    todo: Option<(AnyWindowHandle, Entity<TodoAppView>)>,
    reminder: Option<(AnyWindowHandle, Entity<TodoReminderView>)>,
    tray: Option<(AnyWindowHandle, Entity<TrayMenuView>)>,
    superpanel: Option<(AnyWindowHandle, Entity<SuperPanelView>)>,
    opening_settings: bool,
    opening_search: bool,
    opening_todo: bool,
    opening_reminder: bool,
    opening_tray: bool,
    opening_superpanel: bool,
}

impl OpenWindows {
    fn clear_closed(&mut self, closed_id: WindowId) {
        if self.settings.as_ref().is_some_and(|(h, _)| h.window_id() == closed_id) {
            self.settings = None;
        }
        if self.search.as_ref().is_some_and(|(h, _)| h.window_id() == closed_id) {
            self.search = None;
        }
        if self.todo.as_ref().is_some_and(|(h, _)| h.window_id() == closed_id) {
            self.todo = None;
        }
        if self.reminder.as_ref().is_some_and(|(h, _)| h.window_id() == closed_id) {
            self.reminder = None;
        }
        if self.tray.as_ref().is_some_and(|(h, _)| h.window_id() == closed_id) {
            self.tray = None;
        }
        if self.superpanel.as_ref().is_some_and(|(h, _)| h.window_id() == closed_id) {
            self.superpanel = None;
        }
    }
}

fn open_or_focus_settings(
    wins: Rc<RefCell<OpenWindows>>,
    diag: GpuiHostDiagnostics,
    page: Option<String>,
    sub_tab: Option<String>,
    dark: bool,
    accent: String,
    cx: &mut App,
) {
    // 严格先在独立语句中取出克隆并释放 Ref，杜绝 Rust 2021 if-let 临时借用存活期触发 BorrowMutError 瘫痪全局调度
    let existing = wins.borrow().settings.clone();
    if let Some((handle, view)) = existing {
        let ok = handle
            .update(cx, |_, window, cx| {
                if let Some(p) = page.clone() {
                    view.update(cx, |v, cx| v.navigate(&p, sub_tab.clone(), cx));
                }
                window.activate_window();
            })
            .is_ok();
        if ok {
            reveal_and_focus_own_window(TITLE_SETTINGS);
            return;
        }
        wins.borrow_mut().settings = None;
    }
    if wins.borrow().opening_settings {
        return;
    }
    wins.borrow_mut().opening_settings = true;

    let opts = build_app_window_options(TITLE_SETTINGS, 1180.0, 760.0, 820.0, 580.0, cx);
    let task = gpui_kit::open_window(opts, cx, move |window, cx| {
        apply_gpui_theme(dark, &accent, Some(window), cx);
        cx.new(|cx| SettingsAppView::new(diag, page, dark, accent, window, cx))
    });
    cx.spawn(async move |_| {
        let res = task.await;
        let mut guard = wins.borrow_mut();
        guard.opening_settings = false;
        if let Ok(pair) = res {
            guard.settings = Some(pair);
            drop(guard);
            reveal_and_focus_own_window(TITLE_SETTINGS);
            sync_own_window_backdrop_by_title(TITLE_SETTINGS, dark, current_surface_material());
        }
    })
    .detach();
}

fn open_or_focus_search(
    wins: Rc<RefCell<OpenWindows>>,
    initial_query: Option<String>,
    folder_scope: Option<String>,
    is_toggle: bool,
    dark: bool,
    accent: String,
    cx: &mut App,
) {
    let existing = wins.borrow().search.clone();
    if let Some((handle, view)) = existing {
        // toggle 语义：若当前已可见且未携带新的目录作用域/查询，直接热隐藏归还前台
        if is_toggle
            && initial_query.is_none()
            && folder_scope.is_none()
            && is_own_window_visible(TITLE_SEARCH)
        {
            let _ = handle.update(cx, |_, window, cx| {
                view.update(cx, |v, cx| v.on_hidden_by_toggle(window, cx));
            });
            hide_own_window_by_title(TITLE_SEARCH);
            return;
        }
        let q_clone = initial_query.clone();
        let scope_clone = folder_scope.clone();
        if handle
            .update(cx, |_, window, cx| {
                view.update(cx, |v, cx| {
                    if let Some(scope) = scope_clone {
                        v.apply_folder_scope(Some(scope), window, cx);
                    }
                    v.focus_and_apply_query(q_clone, window, cx);
                });
                window.activate_window();
            })
            .is_ok()
        {
            reveal_and_focus_own_window(TITLE_SEARCH);
            return;
        }
        wins.borrow_mut().search = None;
    }
    if wins.borrow().opening_search {
        return;
    }
    wins.borrow_mut().opening_search = true;

    let opts = build_search_window_options(TITLE_SEARCH, 960.0, 620.0, cx);
    let task = gpui_kit::open_window(opts, cx, move |window, cx| {
        apply_gpui_theme(dark, &accent, Some(window), cx);
        cx.new(|cx| SearchAppView::new(initial_query, folder_scope, dark, accent, window, cx))
    });
    cx.spawn(async move |_| {
        let res = task.await;
        let mut guard = wins.borrow_mut();
        guard.opening_search = false;
        if let Ok(pair) = res {
            guard.search = Some(pair);
            drop(guard);
            reveal_and_focus_own_window(TITLE_SEARCH);
            sync_own_window_backdrop_by_title(TITLE_SEARCH, dark, current_surface_material());
        }
    })
    .detach();
}

fn open_or_focus_todo(
    wins: Rc<RefCell<OpenWindows>>,
    view_name: Option<String>,
    task_id: Option<String>,
    dark: bool,
    accent: String,
    cx: &mut App,
) {
    let existing = wins.borrow().todo.clone();
    if let Some((handle, view)) = existing {
        let target_view = view_name.clone();
        let target_task = task_id.clone();
        if handle
            .update(cx, |_, window, cx| {
                view.update(cx, |v, cx| v.switch_view(target_view, target_task, cx));
                window.activate_window();
            })
            .is_ok()
        {
            reveal_and_focus_own_window(TITLE_TODO);
            return;
        }
        wins.borrow_mut().todo = None;
    }
    if wins.borrow().opening_todo {
        return;
    }
    wins.borrow_mut().opening_todo = true;

    let preview_compact = has_flag("--todo-compact");
    let preview_more = has_flag("--todo-more");
    let preview_detail = has_flag("--todo-detail");
    let preview_popover = parse_flag_value("--todo-popover");
    let preview_theme = parse_flag_value("--todo-preview-theme");

    // 最小宽设为 330px，确保「保持在顶部 (Alt+向上)」画中画专注微窗可无阻收缩至 368×596 DIP
    let opts = build_app_window_options(TITLE_TODO, 1120.0, 720.0, 330.0, 420.0, cx);
    let task = gpui_kit::open_window(opts, cx, move |window, cx| {
        apply_gpui_theme(dark, &accent, Some(window), cx);
        cx.new(|cx| {
            let mut v = TodoAppView::new(view_name, task_id, dark, accent, window, cx);
            if preview_compact
                || preview_more
                || preview_detail
                || preview_popover.is_some()
                || preview_theme.is_some()
            {
                v.apply_preview_flags(
                    preview_compact,
                    preview_more,
                    preview_detail,
                    preview_popover.as_deref(),
                    preview_theme.as_deref(),
                    cx,
                );
            }
            v
        })
    });
    cx.spawn(async move |_| {
        let res = task.await;
        let mut guard = wins.borrow_mut();
        guard.opening_todo = false;
        if let Ok(pair) = res {
            guard.todo = Some(pair);
            drop(guard);
            reveal_and_focus_own_window(TITLE_TODO);
            sync_own_window_backdrop_by_title(TITLE_TODO, dark, current_surface_material());
        }
    })
    .detach();
}

fn show_todo_reminder_window(
    wins: Rc<RefCell<OpenWindows>>,
    payload: Value,
    dark: bool,
    accent: String,
    cx: &mut App,
) {
    let card_data = ReminderCardPayload::from_json(&payload);
    let existing = wins.borrow().reminder.clone();
    if let Some((handle, view)) = existing {
        let data_clone = card_data.clone();
        let ok = handle
            .update(cx, |_, _, cx| {
                view.update(cx, |v, cx| v.update_payload(data_clone, cx));
            })
            .is_ok();
        if ok {
            let _ = place_bottom_right_toast_window(
                REMINDER_WINDOW_TITLE,
                REMINDER_WIDTH_DIP,
                REMINDER_HEIGHT_DIP,
            );
            return;
        }
        wins.borrow_mut().reminder = None;
    }
    if wins.borrow().opening_reminder {
        return;
    }
    wins.borrow_mut().opening_reminder = true;

    let opts = build_floating_popup_options(
        REMINDER_WINDOW_TITLE,
        REMINDER_WIDTH_DIP,
        REMINDER_HEIGHT_DIP,
        cx,
    );
    let task = gpui_kit::open_window(opts, cx, move |window, cx| {
        apply_gpui_theme(dark, &accent, Some(window), cx);
        cx.new(|cx| TodoReminderView::new(card_data, dark, accent, window, cx))
    });
    cx.spawn(async move |_| {
        let res = task.await;
        let mut guard = wins.borrow_mut();
        guard.opening_reminder = false;
        if let Ok(pair) = res {
            guard.reminder = Some(pair);
            drop(guard);
            let _ = place_bottom_right_toast_window(
                REMINDER_WINDOW_TITLE,
                REMINDER_WIDTH_DIP,
                REMINDER_HEIGHT_DIP,
            );
        }
    })
    .detach();
}

fn toggle_tray_window(
    wins: Rc<RefCell<OpenWindows>>,
    anchor: TrayAnchorSpec,
    dark: bool,
    accent: String,
    cx: &mut App,
) {
    let existing = wins.borrow().tray.clone();
    if let Some((handle, view)) = existing {
        if is_own_window_visible(TRAY_WINDOW_TITLE) {
            hide_own_window_by_title(TRAY_WINDOW_TITLE);
            return;
        }
        let invoker = anchor.invoker_dock_hwnd;
        let mut target_h = TRAY_HEIGHT_DIP;
        let ok = handle
            .update(cx, |_, window, cx| {
                view.update(cx, |v, cx| {
                    v.on_shown(invoker, cx);
                    target_h = v.desired_height_dip();
                });
                window.activate_window();
            })
            .is_ok();
        if ok {
            let _ = place_and_focus_popup_window(
                TRAY_WINDOW_TITLE,
                anchor.anchor_x,
                anchor.anchor_y,
                anchor.work_left,
                anchor.work_top,
                anchor.work_right,
                anchor.work_bottom,
                TRAY_WIDTH_DIP,
                target_h,
                anchor.scale,
                true,
            );
            return;
        }
        wins.borrow_mut().tray = None;
    }
    if wins.borrow().opening_tray {
        return;
    }
    wins.borrow_mut().opening_tray = true;

    let invoker = anchor.invoker_dock_hwnd;
    let opts = build_floating_popup_options(TRAY_WINDOW_TITLE, TRAY_WIDTH_DIP, TRAY_HEIGHT_DIP, cx);
    let task = gpui_kit::open_window(opts, cx, move |window, cx| {
        apply_gpui_theme(dark, &accent, Some(window), cx);
        cx.new(|cx| TrayMenuView::new(dark, accent, invoker, window, cx))
    });
    cx.spawn(async move |cx| {
        let res = task.await;
        wins.borrow_mut().opening_tray = false;
        if let Ok((handle, view)) = res {
            wins.borrow_mut().tray = Some((handle, view.clone()));
            let mut target_h = TRAY_HEIGHT_DIP;
            let _ = cx.update(|cx| {
                let _ = handle.update(cx, |_, _, cx| {
                    view.update(cx, |v, cx| {
                        v.on_shown(invoker, cx);
                        target_h = v.desired_height_dip();
                    });
                });
            });
            let _ = place_and_focus_popup_window(
                TRAY_WINDOW_TITLE,
                anchor.anchor_x,
                anchor.anchor_y,
                anchor.work_left,
                anchor.work_top,
                anchor.work_right,
                anchor.work_bottom,
                TRAY_WIDTH_DIP,
                target_h,
                anchor.scale,
                true,
            );
        }
    })
    .detach();
}

fn hide_tray_window() {
    hide_own_window_by_title(TRAY_WINDOW_TITLE);
}

fn show_superpanel_window(
    wins: Rc<RefCell<OpenWindows>>,
    anchor_x: i32,
    anchor_y: i32,
    payload: Value,
    dark: bool,
    accent: String,
    cx: &mut App,
) {
    let existing = wins.borrow().superpanel.clone();
    if let Some((handle, view)) = existing {
        let p_clone = payload.clone();
        let ok = handle
            .update(cx, |_, window, cx| {
                view.update(cx, |v, cx| v.update_payload(p_clone, window, cx));
                window.activate_window();
            })
            .is_ok();
        if ok {
            let _ = place_and_focus_popup_window(
                SUPERPANEL_WINDOW_TITLE,
                anchor_x,
                anchor_y,
                0,
                0,
                0,
                0,
                SUPERPANEL_WIDTH_DIP,
                SUPERPANEL_HEIGHT_DIP,
                1.0,
                false,
            );
            return;
        }
        wins.borrow_mut().superpanel = None;
    }
    if wins.borrow().opening_superpanel {
        return;
    }
    wins.borrow_mut().opening_superpanel = true;

    let opts = build_floating_popup_options(
        SUPERPANEL_WINDOW_TITLE,
        SUPERPANEL_WIDTH_DIP,
        SUPERPANEL_HEIGHT_DIP,
        cx,
    );
    let task = gpui_kit::open_window(opts, cx, move |window, cx| {
        apply_gpui_theme(dark, &accent, Some(window), cx);
        cx.new(|cx| SuperPanelView::new(payload, dark, accent, window, cx))
    });
    cx.spawn(async move |_| {
        let res = task.await;
        let mut guard = wins.borrow_mut();
        guard.opening_superpanel = false;
        if let Ok(pair) = res {
            guard.superpanel = Some(pair);
            drop(guard);
            let _ = place_and_focus_popup_window(
                SUPERPANEL_WINDOW_TITLE,
                anchor_x,
                anchor_y,
                0,
                0,
                0,
                0,
                SUPERPANEL_WIDTH_DIP,
                SUPERPANEL_HEIGHT_DIP,
                1.0,
                false,
            );
        }
    })
    .detach();
}

fn hide_superpanel_window() {
    hide_own_window_by_title(SUPERPANEL_WINDOW_TITLE);
}

fn main() {
    let (gpu_report, warp_applied) = configure_gpu_fallback_before_app_start();
    let mut diag = GpuiHostDiagnostics {
        engine: "gpui",
        gpui_version: "0.3.0",
        gpui_kit_version: "0.13.0",
        pid: std::process::id(),
        working_set_mb: current_working_set_mb(),
        gpu: gpu_report,
        warp_env_hint_applied: warp_applied,
        bundled_font_loaded: None,
    };

    if has_flag("--probe-diagnostics") {
        if let Ok(json) = serde_json::to_string_pretty(&diag) {
            println!("{json}");
        }
        return;
    }

    let rx = init_command_channel();
    let standalone = parse_standalone_mode();
    let ipc_ok = try_connect_parent_pipe(&diag);

    let initial_dark = if has_flag("--dark") {
        true
    } else if has_flag("--light") {
        false
    } else {
        detect_system_dark_mode()
    };
    let initial_accent = parse_flag_value("--accent")
        .map(|s| normalize_accent_id(&s).to_string())
        .unwrap_or_else(|| "blue".to_string());
    if let Some(mat_flag) = parse_flag_value("--material") {
        set_current_surface_material(SurfaceMaterial::from_id(&mat_flag));
    }

    gpui_kit::application()
        .with_assets(Tools3000Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            if ipc_ok {
                // 托管宿主模式必须显式退出，严禁在用户关闭最后一个 GPUI 窗口时误杀常驻宿主进程
                cx.set_quit_mode(QuitMode::Explicit);
            }
            diag.bundled_font_loaded = register_bundled_fonts(cx);
            apply_gpui_theme(initial_dark, &initial_accent, None, cx);

            let wins = Rc::new(RefCell::new(OpenWindows::default()));
            {
                let wins_closed = wins.clone();
                cx.on_window_closed(move |_cx, closed_id| {
                    wins_closed.borrow_mut().clear_closed(closed_id);
                })
                .detach();
            }
            let open_mode = standalone
                .clone()
                .unwrap_or_else(|| if ipc_ok { "ipc".into() } else { "settings".into() });

            let initial_page = parse_flag_value("--page");
            let initial_todo_view = parse_flag_value("--todo-view");
            match open_mode.as_str() {
                "todo" => {
                    open_or_focus_todo(
                        wins.clone(),
                        initial_todo_view,
                        None,
                        initial_dark,
                        initial_accent.clone(),
                        cx,
                    );
                }
                "reminder" => {
                    show_todo_reminder_window(
                        wins.clone(),
                        json!({
                            "taskId": "preview_rem",
                            "listId": "my_day",
                            "title": "核对季度版本发布清单与客户演示材料",
                            "dueDate": "2026-12-14",
                            "reminderAt": "2026-12-14 14:30",
                            "assignee": "陈工",
                        }),
                        initial_dark,
                        initial_accent.clone(),
                        cx,
                    );
                }
                "search" => {
                    open_or_focus_search(wins.clone(), None, None, false, initial_dark, initial_accent.clone(), cx);
                }
                "tray" => {
                    toggle_tray_window(
                        wins.clone(),
                        TrayAnchorSpec {
                            anchor_x: 0,
                            anchor_y: 0,
                            work_left: 0,
                            work_top: 0,
                            work_right: 0,
                            work_bottom: 0,
                            scale: 1.0,
                            invoker_dock_hwnd: 0,
                        },
                        initial_dark,
                        initial_accent.clone(),
                        cx,
                    );
                }
                "superpanel" => {
                    show_superpanel_window(
                        wins.clone(),
                        0,
                        0,
                        json!({}),
                        initial_dark,
                        initial_accent.clone(),
                        cx,
                    );
                }
                "all" => {
                    open_or_focus_settings(
                        wins.clone(),
                        diag.clone(),
                        initial_page.clone(),
                        None,
                        initial_dark,
                        initial_accent.clone(),
                        cx,
                    );
                    open_or_focus_todo(wins.clone(), None, None, initial_dark, initial_accent.clone(), cx);
                    open_or_focus_search(wins.clone(), None, None, false, initial_dark, initial_accent.clone(), cx);
                }
                "ipc" => {
                    // 托管模式静默就绪等待主进程下发窗口指令
                }
                _ => {
                    open_or_focus_settings(
                        wins.clone(),
                        diag.clone(),
                        initial_page.clone(),
                        None,
                        initial_dark,
                        initial_accent.clone(),
                        cx,
                    );
                }
            }

            let diag_loop = diag.clone();
            let mut cur_dark = initial_dark;
            let mut cur_accent = initial_accent.clone();
            cx.spawn(async move |cx| {
                loop {
                    cx.background_executor().timer(Duration::from_millis(25)).await;
                    while let Ok(cmd) = rx.try_recv() {
                        match cmd {
                            HostUiCommand::ShowSettings { page, sub_tab } => {
                                let w = wins.clone();
                                let d = diag_loop.clone();
                                let a = cur_accent.clone();
                                let dk = cur_dark;
                                let _ = cx.update(|cx| {
                                    open_or_focus_settings(w, d, page, sub_tab, dk, a, cx);
                                });
                            }
                            HostUiCommand::ShowSearch {
                                initial_query,
                                folder_scope,
                                is_toggle,
                            } => {
                                let w = wins.clone();
                                let a = cur_accent.clone();
                                let dk = cur_dark;
                                let _ = cx.update(|cx| {
                                    open_or_focus_search(w, initial_query, folder_scope, is_toggle, dk, a, cx);
                                });
                            }
                            HostUiCommand::ShowTodo { view, task_id } => {
                                let w = wins.clone();
                                let a = cur_accent.clone();
                                let dk = cur_dark;
                                let _ = cx.update(|cx| {
                                    open_or_focus_todo(w, view, task_id, dk, a, cx);
                                });
                            }
                            HostUiCommand::ShowTodoReminder { payload } => {
                                let w = wins.clone();
                                let a = cur_accent.clone();
                                let dk = cur_dark;
                                let _ = cx.update(|cx| {
                                    show_todo_reminder_window(w, payload, dk, a, cx);
                                });
                            }
                            HostUiCommand::ReloadTodo => {
                                let w = wins.clone();
                                let _ = cx.update(|cx| {
                                    let todo_slot = w.borrow().todo.clone();
                                    if let Some((h, v)) = todo_slot {
                                        let _ = h.update(cx, |_, _, cx| {
                                            v.update(cx, |view, cx| view.reload_store(cx));
                                        });
                                    }
                                });
                            }
                            HostUiCommand::ToggleTray { anchor } => {
                                let w = wins.clone();
                                let a = cur_accent.clone();
                                let dk = cur_dark;
                                let _ = cx.update(|cx| {
                                    toggle_tray_window(w, anchor, dk, a, cx);
                                });
                            }
                            HostUiCommand::HideTray => {
                                hide_tray_window();
                            }
                            HostUiCommand::ShowSuperPanel {
                                anchor_x,
                                anchor_y,
                                payload,
                            } => {
                                let w = wins.clone();
                                let a = cur_accent.clone();
                                let dk = cur_dark;
                                let _ = cx.update(|cx| {
                                    show_superpanel_window(w, anchor_x, anchor_y, payload, dk, a, cx);
                                });
                            }
                            HostUiCommand::HideSuperPanel => {
                                hide_superpanel_window();
                            }
                            HostUiCommand::HostEvent { target: _, event, payload } => {
                                let w = wins.clone();
                                let _ = cx.update(|cx| {
                                    let tray_slot = w.borrow().tray.clone();
                                    let settings_slot = w.borrow().settings.clone();
                                    let search_slot = w.borrow().search.clone();
                                    if let Some((h, v)) = tray_slot {
                                        let ev = event.clone();
                                        let pl = payload.clone();
                                        let _ = h.update(cx, |_, _, cx| {
                                            v.update(cx, |view, cx| view.handle_host_event(&ev, &pl, cx));
                                        });
                                    }
                                    if let Some((h, v)) = settings_slot {
                                        let ev = event.clone();
                                        let pl = payload.clone();
                                        let _ = h.update(cx, |_, _, cx| {
                                            v.update(cx, |view, cx| view.handle_host_event(&ev, pl, cx));
                                        });
                                    }
                                    if let Some((h, v)) = search_slot {
                                        let ev = event.clone();
                                        let pl = payload.clone();
                                        let _ = h.update(cx, |_, win, cx| {
                                            v.update(cx, |view, cx| view.handle_host_event(&ev, &pl, win, cx));
                                        });
                                    }
                                });
                            }
                            HostUiCommand::SetAppearance {
                                dark,
                                accent,
                                surface_material,
                                lang,
                            } => {
                                if let Some(d) = dark {
                                    cur_dark = d;
                                }
                                if let Some(a) = accent {
                                    cur_accent = normalize_accent_id(&a).to_string();
                                }
                                if let Some(mat) = surface_material {
                                    set_current_surface_material(SurfaceMaterial::from_id(&mat));
                                }
                                let dk = cur_dark;
                                let ac = cur_accent.clone();
                                let cur_mat = current_surface_material();
                                let lg = lang.clone();
                                let w = wins.clone();
                                let _ = cx.update(|cx| {
                                    apply_gpui_theme(dk, &ac, None, cx);
                                    let settings_slot = w.borrow().settings.clone();
                                    let search_slot = w.borrow().search.clone();
                                    let todo_slot = w.borrow().todo.clone();
                                    let reminder_slot = w.borrow().reminder.clone();
                                    let tray_slot = w.borrow().tray.clone();
                                    let super_slot = w.borrow().superpanel.clone();
                                    if let Some((h, v)) = settings_slot {
                                        let _ = h.update(cx, |_, win, cx| {
                                            v.update(cx, |view, cx| {
                                                view.surface_material = cur_mat;
                                                view.set_appearance(dk, ac.clone(), win, cx);
                                                if let Some(ref lang_tag) = lg {
                                                    view.apply_language_tag(lang_tag, cx);
                                                }
                                            });
                                        });
                                    }
                                    if let Some((h, v)) = search_slot {
                                        let _ = h.update(cx, |_, win, cx| {
                                            v.update(cx, |view, cx| view.set_appearance(dk, ac.clone(), win, cx));
                                        });
                                    }
                                    if let Some((h, v)) = todo_slot {
                                        let _ = h.update(cx, |_, win, cx| {
                                            v.update(cx, |view, cx| view.set_appearance(dk, ac.clone(), win, cx));
                                        });
                                    }
                                    if let Some((h, v)) = reminder_slot {
                                        let _ = h.update(cx, |_, win, cx| {
                                            v.update(cx, |view, cx| view.set_appearance(dk, ac.clone(), win, cx));
                                        });
                                    }
                                    if let Some((h, v)) = tray_slot {
                                        let _ = h.update(cx, |_, win, cx| {
                                            v.update(cx, |view, cx| view.set_appearance(dk, ac.clone(), win, cx));
                                        });
                                    }
                                    if let Some((h, v)) = super_slot {
                                        let _ = h.update(cx, |_, win, cx| {
                                            v.update(cx, |view, cx| view.set_appearance(dk, ac.clone(), win, cx));
                                        });
                                    }
                                });
                            }
                            HostUiCommand::Shutdown => {
                                let _ = cx.update(|cx| cx.quit());
                                return;
                            }
                        }
                    }
                }
            })
            .detach();
        });
}
