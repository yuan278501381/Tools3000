// ─────────────────────────────────────────────────────────────────────────────
// kanban_host.rs — 独立看板窗口生命周期管理与待办/看板跨窗即时同步辅助
// ─────────────────────────────────────────────────────────────────────────────

use std::cell::RefCell;
use std::rc::Rc;

use gpui_kit::{App, AppContext as _};

use crate::theme_bridge::{
    apply_gpui_theme, current_effective_accent_id, current_effective_dark_mode,
    current_surface_material, SurfaceMaterial,
};
use crate::views::todo::kanban_window::{KanbanAppView, KANBAN_WINDOW_TITLE};
use crate::window_shell::{
    build_app_window_options, cleanup_own_window_backdrop_cache_by_title,
    reveal_and_focus_own_window, sync_own_window_backdrop_by_title_force,
};
use crate::OpenWindows;

pub(crate) fn open_or_focus_kanban(
    wins: Rc<RefCell<OpenWindows>>,
    board_id: Option<String>,
    task_id: Option<String>,
    dark: bool,
    accent: String,
    cx: &mut App,
) {
    let existing = wins.borrow().kanban.clone();
    if let Some((handle, view)) = existing {
        let target_board = board_id.clone();
        let target_task = task_id.clone();
        if handle
            .update(cx, |_, window, cx| {
                view.update(cx, |v, cx| v.switch_board(target_board, target_task, window, cx));
                window.activate_window();
            })
            .is_ok()
        {
            reveal_and_focus_own_window(KANBAN_WINDOW_TITLE);
            return;
        }
        wins.borrow_mut().kanban = None;
    }
    if wins.borrow().opening_kanban {
        return;
    }
    wins.borrow_mut().opening_kanban = true;

    let live_dark = current_effective_dark_mode(dark);
    let live_accent = current_effective_accent_id(&accent);
    let opts = build_app_window_options(KANBAN_WINDOW_TITLE, 1240.0, 760.0, 720.0, 500.0, cx);
    let task = gpui_kit::open_window(opts, cx, move |window, cx| {
        window.on_window_should_close(cx, move |_window, _cx| {
            cleanup_own_window_backdrop_cache_by_title(KANBAN_WINDOW_TITLE);
            true
        });
        apply_gpui_theme(live_dark, &live_accent, Some(window), cx);
        cx.new(|cx| KanbanAppView::new(board_id, task_id, live_dark, live_accent, window, cx))
    });
    cx.spawn(async move |cx| {
        let res = task.await;
        let mut guard = wins.borrow_mut();
        guard.opening_kanban = false;
        if let Ok(pair) = res {
            guard.kanban = Some(pair);
            drop(guard);
            reveal_and_focus_own_window(KANBAN_WINDOW_TITLE);
            sync_own_window_backdrop_by_title_force(
                KANBAN_WINDOW_TITLE,
                current_effective_dark_mode(dark),
                current_surface_material(),
            );
        }
    })
    .detach();
}

pub(crate) fn clear_closed_kanban(wins: &mut OpenWindows, closed_id: gpui_kit::WindowId) -> bool {
    if wins.kanban.as_ref().is_some_and(|(h, _)| h.window_id() == closed_id) {
        wins.kanban = None;
        true
    } else {
        false
    }
}

pub(crate) fn open_kanban_standalone(
    wins: Rc<RefCell<OpenWindows>>,
    board_id: Option<String>,
    dark: bool,
    accent: String,
    cx: &mut App,
) {
    open_or_focus_kanban(wins, board_id, None, dark, accent, cx);
}

pub(crate) fn open_kanban_command(
    wins: Rc<RefCell<OpenWindows>>,
    board_id: Option<String>,
    task_id: Option<String>,
    dark: bool,
    accent: String,
    cx: &mut App,
) {
    wins.borrow_mut().mark_active();
    open_or_focus_kanban(wins, board_id, task_id, dark, accent, cx);
}

pub(crate) fn sync_kanban_appearance(
    slot: &Option<(gpui_kit::AnyWindowHandle, gpui_kit::Entity<KanbanAppView>)>,
    dark: bool,
    accent: String,
    material: SurfaceMaterial,
    need_notify: bool,
    cx: &mut App,
) {
    if let Some((h, v)) = slot.clone() {
        let _ = h.update(cx, |_, win, cx| {
            crate::theme_bridge::sync_window_rem_size(win);
            v.update(cx, |view, cx| {
                view.sync_appearance_from_host(dark, accent, material, cx);
                if need_notify {
                    cx.notify();
                }
            });
        });
    }
}

pub(crate) fn notify_kanban(
    slot: &Option<(gpui_kit::AnyWindowHandle, gpui_kit::Entity<KanbanAppView>)>,
    cx: &mut App,
) {
    if let Some((h, v)) = slot.clone() {
        let _ = h.update(cx, |_, _, cx| v.update(cx, |_, cx| cx.notify()));
    }
}

pub(crate) fn reload_todo_and_kanban(
    wins: &Rc<RefCell<OpenWindows>>,
    reload_todo: bool,
    reload_kanban: bool,
    cx: &mut App,
) {
    let (todo_slot, kanban_slot) = {
        let g = wins.borrow();
        (
            if reload_todo { g.todo.clone() } else { None },
            if reload_kanban { g.kanban.clone() } else { None },
        )
    };
    if let Some((h, v)) = todo_slot {
        let _ = h.update(cx, |_, _, cx| v.update(cx, |view, cx| view.reload_store(cx)));
    }
    if let Some((h, v)) = kanban_slot {
        let _ = h.update(cx, |_, _, cx| v.update(cx, |view, cx| view.reload_store(cx)));
    }
}
