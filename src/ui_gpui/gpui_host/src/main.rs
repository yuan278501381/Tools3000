// ─────────────────────────────────────────────────────────────────────────────
// main.rs — Tools3000_GpuiHost.exe 统一单进程多窗 GPUI 0.3.0 + GPUI Kit 宿主
//
// 架构亮点：
//   - 单二进制共享唯一一份 GPUI 0.3.0 + GPUI Kit 引擎（0 重复链接体积）；
//   - 启动前自动运行 DXGI / VM / RDP / WARP 探针，虚拟机与无独显环境自动安全回退；
//   - 单例窗口激活复用（不重复弹窗），完整支持原生 Windows 8 向缩放与 Aero Snap；
//   - 支持两种模式：
//       1. 宿主全双工托管模式 (--c2h <pipe> --h2c <pipe> --parent-pid <pid>)；
//       2. 独立直开/验证模式 (--standalone=settings|search|todo|all 或 --probe-diagnostics)。
// ─────────────────────────────────────────────────────────────────────────────

#![cfg_attr(not(debug_assertions), windows_subsystem = "windows")]

mod host_router;
mod theme_bridge;
mod ui_primitives;
mod views;
mod window_shell;

use std::cell::RefCell;
use std::rc::Rc;
use std::time::Duration;

use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity};

use crate::host_router::{init_command_channel, try_connect_parent_pipe, HostUiCommand};
use crate::theme_bridge::{apply_gpui_theme, detect_system_dark_mode, register_bundled_fonts};
use crate::views::search_view::SearchAppView;
use crate::views::settings_view::SettingsAppView;
use crate::views::todo_view::TodoAppView;
use crate::window_shell::{
    build_app_window_options, build_search_window_options, configure_gpu_fallback_before_app_start,
    current_working_set_mb, reveal_and_focus_own_window, GpuiHostDiagnostics,
};

const TITLE_SETTINGS: &str = "Tools3000 设置中心";
const TITLE_SEARCH: &str = "Tools3000 全局秒搜";
const TITLE_TODO: &str = "Tools3000 To Do";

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
    if let Some((handle, view)) = wins.borrow().settings.clone() {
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

    let opts = build_app_window_options(TITLE_SETTINGS, 1180.0, 760.0, 880.0, 600.0, cx);
    let task = gpui_kit::open_window(opts, cx, move |window, cx| {
        apply_gpui_theme(dark, &accent, Some(window), cx);
        cx.new(|cx| SettingsAppView::new(diag, page, dark, accent, window, cx))
    });
    cx.spawn(async move |_| {
        if let Ok(pair) = task.await {
            wins.borrow_mut().settings = Some(pair);
            reveal_and_focus_own_window(TITLE_SETTINGS);
        }
    })
    .detach();
}

fn open_or_focus_search(
    wins: Rc<RefCell<OpenWindows>>,
    initial_query: Option<String>,
    dark: bool,
    accent: String,
    cx: &mut App,
) {
    if let Some((handle, view)) = wins.borrow().search.clone() {
        let q_clone = initial_query.clone();
        if handle
            .update(cx, |_, window, cx| {
                view.update(cx, |v, cx| v.focus_and_apply_query(q_clone, window, cx));
                window.activate_window();
            })
            .is_ok()
        {
            reveal_and_focus_own_window(TITLE_SEARCH);
            return;
        }
        wins.borrow_mut().search = None;
    }
    let opts = build_search_window_options(TITLE_SEARCH, 920.0, 590.0, cx);
    let task = gpui_kit::open_window(opts, cx, move |window, cx| {
        apply_gpui_theme(dark, &accent, Some(window), cx);
        cx.new(|cx| SearchAppView::new(initial_query, dark, accent, window, cx))
    });
    cx.spawn(async move |_| {
        if let Ok(pair) = task.await {
            wins.borrow_mut().search = Some(pair);
            reveal_and_focus_own_window(TITLE_SEARCH);
        }
    })
    .detach();
}

fn open_or_focus_todo(
    wins: Rc<RefCell<OpenWindows>>,
    view_name: Option<String>,
    dark: bool,
    accent: String,
    cx: &mut App,
) {
    if let Some((handle, _)) = wins.borrow().todo.clone() {
        if handle
            .update(cx, |_, window, _| {
                window.activate_window();
            })
            .is_ok()
        {
            reveal_and_focus_own_window(TITLE_TODO);
            return;
        }
        wins.borrow_mut().todo = None;
    }
    let opts = build_app_window_options(TITLE_TODO, 1080.0, 700.0, 780.0, 520.0, cx);
    let task = gpui_kit::open_window(opts, cx, move |window, cx| {
        apply_gpui_theme(dark, &accent, Some(window), cx);
        cx.new(|cx| TodoAppView::new(view_name, dark, accent, window, cx))
    });
    cx.spawn(async move |_| {
        if let Ok(pair) = task.await {
            wins.borrow_mut().todo = Some(pair);
            reveal_and_focus_own_window(TITLE_TODO);
        }
    })
    .detach();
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
    let initial_accent = "blue".to_string();

    gpui_kit::application()
        .with_assets(gpui_kit::assets::Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            diag.bundled_font_loaded = register_bundled_fonts(cx);
            apply_gpui_theme(initial_dark, &initial_accent, None, cx);

            let wins = Rc::new(RefCell::new(OpenWindows::default()));
            let open_mode = standalone
                .clone()
                .unwrap_or_else(|| if ipc_ok { "ipc".into() } else { "settings".into() });

            let initial_page = parse_flag_value("--page");
            match open_mode.as_str() {
                "todo" => {
                    open_or_focus_todo(wins.clone(), None, initial_dark, initial_accent.clone(), cx);
                }
                "search" => {
                    open_or_focus_search(wins.clone(), None, initial_dark, initial_accent.clone(), cx);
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
                    open_or_focus_todo(wins.clone(), None, initial_dark, initial_accent.clone(), cx);
                    open_or_focus_search(wins.clone(), None, initial_dark, initial_accent.clone(), cx);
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
                            HostUiCommand::ShowSearch { initial_query } => {
                                let w = wins.clone();
                                let a = cur_accent.clone();
                                let dk = cur_dark;
                                let _ = cx.update(|cx| {
                                    open_or_focus_search(w, initial_query, dk, a, cx);
                                });
                            }
                            HostUiCommand::ShowTodo { view } => {
                                let w = wins.clone();
                                let a = cur_accent.clone();
                                let dk = cur_dark;
                                let _ = cx.update(|cx| {
                                    open_or_focus_todo(w, view, dk, a, cx);
                                });
                            }
                            HostUiCommand::SetAppearance { dark, accent, .. } => {
                                if let Some(d) = dark {
                                    cur_dark = d;
                                }
                                if let Some(a) = accent {
                                    cur_accent = a;
                                }
                                let dk = cur_dark;
                                let ac = cur_accent.clone();
                                let w = wins.clone();
                                let _ = cx.update(|cx| {
                                    apply_gpui_theme(dk, &ac, None, cx);
                                    if let Some((h, v)) = w.borrow().settings.clone() {
                                        let _ = h.update(cx, |_, win, cx| {
                                            v.update(cx, |view, cx| view.set_appearance(dk, ac.clone(), win, cx));
                                        });
                                    }
                                    if let Some((h, v)) = w.borrow().search.clone() {
                                        let _ = h.update(cx, |_, win, cx| {
                                            v.update(cx, |view, cx| view.set_appearance(dk, ac.clone(), win, cx));
                                        });
                                    }
                                    if let Some((h, v)) = w.borrow().todo.clone() {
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
