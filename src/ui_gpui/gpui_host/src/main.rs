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
mod color_management;
mod filter_bar;
mod floating_dropdown;
mod host_router;
mod i18n;
mod ipc_errors;
mod memory_governor;
mod power_monitor;
mod responsive_primitives;
mod theme_bridge;
mod typography;
mod ui_primitives;
mod views;
mod window_placement;
mod window_lifecycle;
mod window_shell;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Duration;

use gpui_kit::{App, AppContext as _, QuitMode};
use serde_json::{json, Value};

use crate::assets_icons::Tools3000Assets;
use crate::host_router::{
    init_command_channel, resolve_gpui_host_boot_action, sibling_main_exe_path,
    try_connect_parent_pipe_detailed, try_forward_launch_sibling_main_exe,
    write_boot_failure_diagnostic, GpuiHostBootAction, HostUiCommand, TrayAnchorSpec,
};
use crate::memory_governor::{GpuiMemoryConfig, GpuiMemoryPolicy};
use crate::theme_bridge::{
    apply_gpui_theme, current_effective_accent_id, current_effective_dark_mode,
    current_surface_material, detect_system_dark_mode, has_preferred_cjk_font_installed,
    normalize_accent_id, read_bundled_font_bytes, register_bundled_font_bytes,
    set_current_surface_material, sync_theme_font_for_current_locale, SurfaceMaterial,
};
use crate::views::quicklook::{QuickLookAppView, QUICKLOOK_WINDOW_TITLE};
use crate::views::search_view::SearchAppView;
use crate::views::settings_view::SettingsAppView;
use crate::views::superpanel_view::{SuperPanelView, SUPERPANEL_WINDOW_TITLE};
use crate::views::todo::quick_add::{
    place_and_focus_quick_add_centered, predict_quick_add_origin_dip, TodoQuickAddView,
    QUICK_ADD_HEIGHT_DIP, QUICK_ADD_WIDTH_DIP, QUICK_ADD_WINDOW_TITLE,
};
use crate::views::todo::reminder_popup::{
    ReminderCardPayload, TodoReminderView, REMINDER_HEIGHT_DIP, REMINDER_WIDTH_DIP,
    REMINDER_WINDOW_TITLE,
};
use crate::views::todo::{TodoAppView, TODO_WINDOW_TITLE};
use crate::views::translator_view::{
    TranslatorAppView, TRANSLATOR_DEFAULT_HEIGHT_DIP, TRANSLATOR_DEFAULT_WIDTH_DIP,
    TRANSLATOR_MIN_HEIGHT_DIP, TRANSLATOR_MIN_WIDTH_DIP, TRANSLATOR_WINDOW_TITLE,
};
use crate::views::tray_view::{
    TrayMenuView, TRAY_DEFAULT_HEIGHT_DIP, TRAY_DEFAULT_WIDTH_DIP, TRAY_WINDOW_TITLE,
};
use crate::window_lifecycle::{
    coalesce_search_toggle_batch, is_search_show_epoch_current, managed_suspendable_titles,
    run_explicit_memory_trim, run_memory_governance_tick, OpenWindows, SearchToggleDecision,
};
use crate::window_shell::{
    build_app_window_options, build_floating_popup_options,
    build_material_popup_options_for_anchor, build_search_window_options,
    build_settings_window_options, build_translator_window_options,
    cleanup_own_window_backdrop_cache_by_title, configure_gpu_fallback_before_app_start,
    configure_gpu_fallback_fast_before_app_start, current_working_set_mb,
    cursor_or_point_monitor_work_and_scale, find_own_window_hwnd_u64, focus_popup_window_by_title,
    hide_own_window_by_title, is_own_window_visible, is_search_window_foreground_on_current_desktop,
    place_and_focus_popup_window, place_bottom_right_toast_window, place_hidden_popup_window,
    predict_popup_origin_dip, restore_search_window_placement_and_check_maximized,
    restore_settings_window_placement_and_check_maximized,
    restore_translator_window_placement_and_check_maximized, reveal_and_focus_own_window,
    reveal_and_focus_own_window_with_maximize, save_settings_window_placement,
    save_translator_window_placement, sync_own_popup_backdrop_by_title,
    sync_own_popup_backdrop_by_title_force, sync_own_window_backdrop_by_title,
    sync_own_window_backdrop_by_title_force, DEFAULT_SETTINGS_HEIGHT_DIP,
    DEFAULT_SETTINGS_WIDTH_DIP, GpuiHostDiagnostics,
};

pub(crate) const TITLE_SETTINGS: &str = "Tools3000 设置中心";
pub(crate) const TITLE_SEARCH: &str = "Tools3000 搜索";
const TITLE_TODO: &str = TODO_WINDOW_TITLE;

const TRAY_WIDTH_DIP: f32 = TRAY_DEFAULT_WIDTH_DIP;
const TRAY_HEIGHT_DIP: f32 = TRAY_DEFAULT_HEIGHT_DIP;
const SUPERPANEL_WIDTH_DIP: f32 = 392.0;
const SUPERPANEL_HEIGHT_DIP: f32 = 430.0;
static SUPERPANEL_SHOW_GEN: AtomicU64 = AtomicU64::new(0);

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

fn open_or_focus_settings(
    wins: Rc<RefCell<OpenWindows>>,
    diag: GpuiHostDiagnostics,
    page: Option<String>,
    sub_tab: Option<String>,
    dark: bool,
    accent: String,
    cx: &mut App,
) {
    // 始终对齐进程级主题/强调色单一事实源，防止设置页切换深浅色后重开窗口误用过期闭包副本
    let live_dark = current_effective_dark_mode(dark);
    let live_accent = current_effective_accent_id(&accent);

    // 严格先在独立语句中取出克隆并释放 Ref，杜绝 Rust 2021 if-let 临时借用存活期触发 BorrowMutError 瘫痪全局调度
    let existing = wins.borrow().settings.clone();
    if let Some((handle, view)) = existing {
        wins.borrow_mut().settings_hidden_since = None;
        let was_visible = is_own_window_visible(TITLE_SETTINGS);
        let ok = handle
            .update(cx, |_, _window, cx| {
                if let Some(p) = page.clone() {
                    view.update(cx, |v, cx| v.navigate(&p, sub_tab.clone(), cx));
                } else if !was_visible {
                    view.update(cx, |v, cx| v.refresh_current_page_on_reopen(cx));
                }
                // 严禁调用 window.activate_window()：规避 GPUI 异步消费陈旧 initial_placement 覆写窗口尺寸并注入假 Alt
            })
            .is_ok();
        if ok {
            if !was_visible {
                let (_restored, want_max) =
                    restore_settings_window_placement_and_check_maximized(TITLE_SETTINGS);
                reveal_and_focus_own_window_with_maximize(TITLE_SETTINGS, want_max);
            } else {
                reveal_and_focus_own_window(TITLE_SETTINGS);
            }
            window_placement::sync_existing_window_color_and_backdrop(
                TITLE_SETTINGS,
                handle,
                live_dark,
                &live_accent,
                !was_visible,
                cx,
            );
            return;
        }
        wins.borrow_mut().settings = None;
    }
    if wins.borrow().opening_settings {
        return;
    }
    wins.borrow_mut().opening_settings = true;

    let opts = build_settings_window_options(
        TITLE_SETTINGS,
        DEFAULT_SETTINGS_WIDTH_DIP,
        DEFAULT_SETTINGS_HEIGHT_DIP,
        820.0,
        580.0,
        cx,
    );
    let accent_in_view = live_accent.clone();
    let accent_after = live_accent;
    let task = gpui_kit::open_window(opts, cx, move |window, cx| {
        theme_bridge::register_main_window_id(window.window_handle().window_id());
        // 趁 HWND 鲜活时在窗口关闭前持久化最终位置与最大化态，并清空 DWM 句柄缓存防止句柄复用污染
        window.on_window_should_close(cx, move |_window, _cx| {
            save_settings_window_placement(TITLE_SETTINGS);
            cleanup_own_window_backdrop_cache_by_title(TITLE_SETTINGS);
            true
        });
        apply_gpui_theme(live_dark, &accent_in_view, Some(window), cx);
        cx.new(|cx| SettingsAppView::new(diag, page, sub_tab, live_dark, accent_in_view, window, cx))
    });
    cx.spawn(async move |cx| {
        let res = task.await;
        let pending_wf = {
            let mut guard = wins.borrow_mut();
            guard.opening_settings = false;
            if let Ok(ref pair) = res {
                guard.settings = Some(pair.clone());
                guard.pending_workflow_approval.take()
            } else {
                None
            }
        };
        if let Ok(pair) = res {
            let handle = pair.0;

            if let Some(wf_payload) = pending_wf {
                let _ = handle.update(cx, |_, _, cx| {
                    pair.1.update(cx, |v, cx| {
                        v.enqueue_workflow_approval_payload(wf_payload, cx);
                    });
                });
            }

            let _ = window_shell::register_main_window_hwnd_by_title(
                handle.window_id(),
                TITLE_SETTINGS,
            );
            // 隐藏态精准落位 + 首帧同步揭幕，杜绝居中闪现再跳位及浅色亚克力灰白惨雾
            let (_restored, want_max) =
                restore_settings_window_placement_and_check_maximized(TITLE_SETTINGS);
            window_placement::reveal_remembered_window_after_first_frame(
                TITLE_SETTINGS,
                handle,
                want_max,
                live_dark,
                accent_after,
                cx,
            )
            .await;
        }
    })
    .detach();
}

fn open_or_focus_search(
    wins: Rc<RefCell<OpenWindows>>,
    initial_query: Option<String>,
    folder_scope: Option<Option<String>>,
    is_toggle: bool,
    dark: bool,
    accent: String,
    cx: &mut App,
) {
    let has_non_empty_query = initial_query.as_deref().is_some_and(|s| !s.trim().is_empty());
    let has_payload = has_non_empty_query || folder_scope.is_some();
    let (existing, search_gate) = {
        let mut g = wins.borrow_mut();
        g.sync_search_fields_from_gate();
        (g.search.clone(), g.search_gate.clone())
    };
    if let Some((handle, view)) = existing {
        // 世界级热键语义（结合权威逻辑态 search_desired_visible 与前台实况裁决开关，彻底封死极速连按竞态）：
        //   - 若用户已显式选中结果行 -> 再次按搜索快捷键直接触发 QuickLook 快速预览；
        //   - 若未选中任何结果行或上一条复显任务仍在途 -> 立即递增 epoch 作废在途复显并隐藏搜索窗！
        let mut view_recently_shown = false;
        let _ = handle.update(cx, |_, _, cx| {
            view_recently_shown = view.read(cx).is_visible_and_active_toggle_candidate();
        });
        let fg_on_current_desktop = is_search_window_foreground_on_current_desktop(TITLE_SEARCH);
        let visible_now = is_own_window_visible(TITLE_SEARCH);
        let decision = wins.borrow_mut().decide_search_for_existing(
            is_toggle,
            has_payload,
            fg_on_current_desktop,
            visible_now,
            view_recently_shown,
        );
        match decision {
            SearchToggleDecision::Hide { .. } => {
                if fg_on_current_desktop || (visible_now && view_recently_shown) {
                    let mut handled_as_preview = false;
                    let _ = handle.update(cx, |_, window, cx| {
                        view.update(cx, |v, cx| {
                            handled_as_preview = v.handle_search_hotkey_when_foreground(window, cx);
                        });
                    });
                    if handled_as_preview {
                        // 作为 QuickLook 预览触发消费了按键，搜索窗继续保持逻辑可见态
                        let _ = wins.borrow_mut().begin_search_show();
                        return;
                    }
                }
                let _ = handle.update(cx, |_, window, cx| {
                    view.update(cx, |v, cx| v.on_hidden_by_toggle(window, cx));
                });
                hide_own_window_by_title(TITLE_SEARCH);
                sync_gpui_search_state_to_cpp(false);
                return;
            }
            SearchToggleDecision::Show { epoch: req_epoch } => {
                let q_clone = initial_query.clone();
                let scope_clone = folder_scope.clone();
                let accent_sync = accent.clone();
                let view_for_restore = view.clone();
                if handle
                    .update(cx, |_, window, cx| {
                        view.update(cx, |v, cx| {
                            // 先锁住位置恢复保护位，防止窗口从隐藏复显前误写盘覆盖用户记忆坐标
                            v.mark_placement_restoring();
                            let scope_triggered = if let Some(next_scope) = scope_clone {
                                v.apply_folder_scope(next_scope, window, cx)
                            } else {
                                false
                            };
                            v.focus_and_apply_query(q_clone, scope_triggered, window, cx);
                        });
                    })
                    .is_ok()
                {
                    // 严格脱离 &mut App (AppCell) 借用栈后再执行跨屏定位与窗口几何还原：
                    // 1. 先校验 epoch == current_epoch && search_desired_visible，过期任务立即静默作废；
                    // 2. 在隐藏态 1:1 复原记忆坐标与尺寸（0 居中闪烁）；
                    // 3. 再次校验 epoch 后一次性置前显现并解锁位置记忆。
                    let h_async = handle;
                    let gate_async = search_gate.clone();
                    cx.spawn(async move |cx| {
                        if !is_search_show_epoch_current(&gate_async, req_epoch) {
                            return;
                        }
                        let (_restored, want_max) =
                            restore_search_window_placement_and_check_maximized(TITLE_SEARCH);
                        let color_changed =
                            window_shell::sync_color_profile_for_window_title(TITLE_SEARCH);
                        if !is_search_show_epoch_current(&gate_async, req_epoch) {
                            return;
                        }
                        reveal_and_focus_own_window_with_maximize(TITLE_SEARCH, want_max);
                        sync_gpui_search_state_to_cpp(true);
                        cx.update(|cx| {
                            if !is_search_show_epoch_current(&gate_async, req_epoch) {
                                return;
                            }
                            let _ = h_async.update(cx, |_, window, cx| {
                                if color_changed {
                                    apply_gpui_theme(dark, &accent_sync, Some(window), cx);
                                }
                                view_for_restore.update(cx, |v, cx| {
                                    v.mark_placement_restored();
                                    v.refocus_query_input(window, cx);
                                });
                            });
                        });
                    })
                    .detach();
                    return;
                }
                let mut g = wins.borrow_mut();
                g.search = None;
                let _ = g.mark_search_hidden();
            }
        }
    }
    if wins.borrow().opening_search {
        // 冷启建窗期间再次按下 Alt+Space：通过权威状态机直接翻转 desired_visible 并递增 epoch
        let _ = wins
            .borrow_mut()
            .decide_search_while_opening(is_toggle, has_payload);
        return;
    }
    let req_epoch = {
        let mut g = wins.borrow_mut();
        g.opening_search = true;
        g.begin_search_show()
    };

    let init_folder_scope = folder_scope.flatten();
    let opts = build_search_window_options(TITLE_SEARCH, 980.0, 640.0, cx);
    let gate_for_view = search_gate.clone();
    let task = gpui_kit::open_window(opts, cx, move |window, cx| {
        theme_bridge::register_main_window_id(window.window_handle().window_id());
        apply_gpui_theme(dark, &accent, Some(window), cx);
        cx.new(|cx| {
            let mut v =
                SearchAppView::new(initial_query, init_folder_scope, dark, accent, window, cx);
            let gate_cb = gate_for_view.clone();
            v.set_on_hidden_callback(Arc::new(move || {
                if let Ok(mut g) = gate_cb.lock() {
                    let _ = g.mark_hidden();
                }
            }));
            v
        })
    });
    let gate_for_task = search_gate;
    cx.spawn(async move |cx| {
        let res = task.await;
        let pair_opt = {
            let mut guard = wins.borrow_mut();
            guard.opening_search = false;
            guard.sync_search_fields_from_gate();
            if let Ok(pair) = res {
                let p = pair.clone();
                guard.search = Some(pair);
                Some(p)
            } else {
                let _ = guard.mark_search_hidden();
                None
            }
        };
        if let Some((handle, view)) = pair_opt {
            let _ = window_shell::register_main_window_hwnd_by_title(
                handle.window_id(),
                TITLE_SEARCH,
            );
            // 读取建窗完成瞬间的权威逻辑态与最新 epoch（完美支持冷启期间 1/2/3 次连续翻转：
            // 偶数次 -> desired_visible=false 立即静默隐藏；奇数次 -> 以最新 reveal_epoch 进入首帧揭幕校验）
            let (want_visible_now, reveal_epoch) = gate_for_task
                .lock()
                .map(|g| (g.desired_visible, g.toggle_epoch))
                .unwrap_or((false, req_epoch));
            if !want_visible_now {
                cx.update(|cx| {
                    let _ = handle.update(cx, |_, window, cx| {
                        view.update(cx, |v, cx| v.on_hidden_by_toggle(window, cx));
                    });
                });
                hide_own_window_by_title(TITLE_SEARCH);
                sync_gpui_search_state_to_cpp(false);
                return;
            }
            let (_restored, want_max) =
                restore_search_window_placement_and_check_maximized(TITLE_SEARCH);
            let live_dark = current_effective_dark_mode(dark);
            sync_own_window_backdrop_by_title_force(TITLE_SEARCH, live_dark, current_surface_material());

            // 冷启建窗等待首帧 GPU 提交（window.on_next_frame）+ 150ms 兜底后再揭幕，
            // 彻底杜绝首帧闪白/黑底，且揭幕前强校验 reveal_epoch 防止过期任务拉起已取消窗口。
            let revealed_once = Arc::new(AtomicBool::new(false));
            let reveal_on_frame_once = revealed_once.clone();
            let gate_frame = gate_for_task.clone();
            let handle_frame = handle;
            let view_frame = view.clone();
            cx.update(|cx| {
                let _ = handle.update(cx, |_, window, _cx| {
                    if power_monitor::is_display_power_off() {
                        return;
                    }
                    window.refresh();
                    window.on_next_frame(move |_window, cx| {
                        if reveal_on_frame_once.swap(true, Ordering::AcqRel) {
                            return;
                        }
                        cx.spawn(async move |cx| {
                            if !is_search_show_epoch_current(&gate_frame, reveal_epoch) {
                                hide_own_window_by_title(TITLE_SEARCH);
                                sync_gpui_search_state_to_cpp(false);
                                return;
                            }
                            reveal_and_focus_own_window_with_maximize(TITLE_SEARCH, want_max);
                            sync_gpui_search_state_to_cpp(true);
                            cx.update(|cx| {
                                if !is_search_show_epoch_current(&gate_frame, reveal_epoch) {
                                    return;
                                }
                                let _ = handle_frame.update(cx, |_, window, cx| {
                                    view_frame.update(cx, |v, cx| {
                                        v.mark_placement_restored();
                                        v.refocus_query_input(window, cx);
                                    });
                                });
                            });
                        })
                        .detach();
                    });
                });
            });

            // 150ms 兜底：若隐藏态未触发首帧 VSync 回调，确保窗口仍按时揭幕（同样强校验 reveal_epoch）
            let gate_fallback = gate_for_task.clone();
            cx.background_executor()
                .timer(Duration::from_millis(150))
                .await;
            if revealed_once.swap(true, Ordering::AcqRel) {
                return;
            }
            if !is_search_show_epoch_current(&gate_fallback, reveal_epoch) {
                hide_own_window_by_title(TITLE_SEARCH);
                sync_gpui_search_state_to_cpp(false);
                return;
            }
            reveal_and_focus_own_window_with_maximize(TITLE_SEARCH, want_max);
            sync_gpui_search_state_to_cpp(true);
            cx.update(|cx| {
                if !is_search_show_epoch_current(&gate_fallback, reveal_epoch) {
                    return;
                }
                let _ = handle.update(cx, |_, window, cx| {
                    view.update(cx, |v, cx| {
                        v.mark_placement_restored();
                        v.refocus_query_input(window, cx);
                    });
                });
            });
        }
    })
    .detach();
}

fn sync_gpui_search_state_to_cpp(visible: bool) {
    if !crate::host_router::is_ipc_connected() {
        return;
    }
    let hwnd = find_own_window_hwnd_u64(TITLE_SEARCH);
    tools3000_ipc_client::call_rpc_fire_and_forget(
        "quicklook",
        "quicklook.syncSearchState",
        json!({ "visible": visible, "hwnd": hwnd }),
    );
}

fn open_or_focus_quicklook(
    wins: Rc<RefCell<OpenWindows>>,
    path: String,
    preview_only: bool,
    dark: bool,
    accent: String,
    cx: &mut App,
) {
    let existing = wins.borrow().quicklook.clone();
    if let Some((handle, view)) = existing {
        let already_visible = is_own_window_visible(QUICKLOOK_WINDOW_TITLE);
        let p_clone = path.clone();
        let accent_sync = accent.clone();
        if handle
            .update(cx, |_, window, cx| {
                view.update(cx, |v, cx| v.show_file(p_clone, already_visible || preview_only, window, cx));
                // 显窗与聚焦统一交由 reveal_and_focus_own_window，严禁调用 window.activate_window()
            })
            .is_ok()
        {
            let h_async = handle;
            cx.spawn(async move |cx| {
                if !preview_only || !already_visible {
                    reveal_and_focus_own_window(QUICKLOOK_WINDOW_TITLE);
                }
                if window_shell::sync_color_profile_for_window_title(QUICKLOOK_WINDOW_TITLE) {
                    cx.update(|cx| {
                        let _ = h_async.update(cx, |_, window, cx| {
                            apply_gpui_theme(dark, &accent_sync, Some(window), cx);
                        });
                    });
                }
                sync_own_window_backdrop_by_title(
                    QUICKLOOK_WINDOW_TITLE,
                    dark,
                    current_surface_material(),
                );
            })
            .detach();
            return;
        }
        wins.borrow_mut().quicklook = None;
    }
    if wins.borrow().opening_quicklook {
        return;
    }
    wins.borrow_mut().opening_quicklook = true;

    let live_dark = current_effective_dark_mode(dark);
    let live_accent = current_effective_accent_id(&accent);
    let opts = build_app_window_options(QUICKLOOK_WINDOW_TITLE, 940.0, 660.0, 520.0, 360.0, cx);
    let accent_in_view = live_accent.clone();
    let accent_after = live_accent;
    let task = gpui_kit::open_window(opts, cx, move |window, cx| {
        theme_bridge::register_main_window_id(window.window_handle().window_id());
        window.on_window_should_close(cx, move |_window, _cx| {
            cleanup_own_window_backdrop_cache_by_title(QUICKLOOK_WINDOW_TITLE);
            true
        });
        apply_gpui_theme(live_dark, &accent_in_view, Some(window), cx);
        cx.new(|cx| QuickLookAppView::new(path, live_dark, accent_in_view, window, cx))
    });
    cx.spawn(async move |cx| {
        let res = task.await;
        let mut guard = wins.borrow_mut();
        guard.opening_quicklook = false;
        if let Ok(pair) = res {
            let handle = pair.0;
            guard.quicklook = Some(pair);
            drop(guard);
            let _ = window_shell::register_main_window_hwnd_by_title(
                handle.window_id(),
                QUICKLOOK_WINDOW_TITLE,
            );
            reveal_and_focus_own_window(QUICKLOOK_WINDOW_TITLE);
            if window_shell::sync_color_profile_for_window_title(QUICKLOOK_WINDOW_TITLE) {
                cx.update(|cx| {
                    let _ = handle.update(cx, |_, window, cx| {
                        apply_gpui_theme(dark, &accent_after, Some(window), cx);
                    });
                });
            }
            sync_own_window_backdrop_by_title_force(
                QUICKLOOK_WINDOW_TITLE,
                current_effective_dark_mode(dark),
                current_surface_material(),
            );
        }
    })
    .detach();
}

fn hide_quicklook_window(wins: Rc<RefCell<OpenWindows>>, cx: &mut App) {
    let slot = wins.borrow().quicklook.clone();
    if let Some((handle, view)) = slot {
        let _ = handle.update(cx, |_, _, cx| {
            view.update(cx, |v, cx| v.hide_self(cx));
        });
    } else {
        let _ = hide_own_window_by_title(QUICKLOOK_WINDOW_TITLE);
    }
}

fn open_or_focus_translator(
    wins: Rc<RefCell<OpenWindows>>,
    initial_text: Option<String>,
    auto_translate: bool,
    is_toggle: bool,
    dark: bool,
    accent: String,
    cx: &mut App,
) {
    let has_text = initial_text
        .as_deref()
        .is_some_and(|s| !s.trim().is_empty());
    let existing = wins.borrow().translator.clone();
    if let Some((handle, view)) = existing {
        let was_visible = is_own_window_visible(TRANSLATOR_WINDOW_TITLE);
        if is_toggle && !has_text && was_visible {
            let _ = handle.update(cx, |_, _, cx| {
                view.update(cx, |v, cx| v.hide_self(cx));
            });
            return;
        }
        let text_clone = initial_text.clone();
        let accent_sync = accent.clone();
        let ok = handle
            .update(cx, |_, window, cx| {
                view.update(cx, |v, cx| {
                    v.on_reshown(text_clone, auto_translate, window, cx);
                });
                // 显窗与聚焦统一交由 reveal_and_focus_own_window[_with_maximize]，严禁调用 window.activate_window()
            })
            .is_ok();
        if ok {
            if !was_visible {
                let (_restored, want_max) =
                    restore_translator_window_placement_and_check_maximized(TRANSLATOR_WINDOW_TITLE);
                reveal_and_focus_own_window_with_maximize(TRANSLATOR_WINDOW_TITLE, want_max);
            } else {
                reveal_and_focus_own_window(TRANSLATOR_WINDOW_TITLE);
            }
            window_placement::sync_existing_window_color_and_backdrop(
                TRANSLATOR_WINDOW_TITLE,
                handle,
                dark,
                &accent_sync,
                true,
                cx,
            );
            return;
        }
        wins.borrow_mut().translator = None;
    }
    if wins.borrow().opening_translator {
        return;
    }
    wins.borrow_mut().opening_translator = true;

    let live_dark = current_effective_dark_mode(dark);
    let live_accent = current_effective_accent_id(&accent);
    let opts = build_translator_window_options(
        TRANSLATOR_WINDOW_TITLE,
        TRANSLATOR_DEFAULT_WIDTH_DIP,
        TRANSLATOR_DEFAULT_HEIGHT_DIP,
        TRANSLATOR_MIN_WIDTH_DIP,
        TRANSLATOR_MIN_HEIGHT_DIP,
        cx,
    );
    let accent_in_view = live_accent.clone();
    let accent_after = live_accent;
    let task = gpui_kit::open_window(opts, cx, move |window, cx| {
        theme_bridge::register_main_window_id(window.window_handle().window_id());
        window.on_window_should_close(cx, move |_window, _cx| {
            save_translator_window_placement(TRANSLATOR_WINDOW_TITLE);
            cleanup_own_window_backdrop_cache_by_title(TRANSLATOR_WINDOW_TITLE);
            true
        });
        apply_gpui_theme(live_dark, &accent_in_view, Some(window), cx);
        cx.new(|cx| {
            TranslatorAppView::new(
                initial_text,
                auto_translate,
                live_dark,
                accent_in_view,
                window,
                cx,
            )
        })
    });
    cx.spawn(async move |cx| {
        let res = task.await;
        {
            let mut guard = wins.borrow_mut();
            guard.opening_translator = false;
            if let Ok(ref pair) = res {
                guard.translator = Some(pair.clone());
            }
        }
        if let Ok(pair) = res {
            let handle = pair.0;

            let _ = window_shell::register_main_window_hwnd_by_title(
                handle.window_id(),
                TRANSLATOR_WINDOW_TITLE,
            );
            let (_restored, want_max) =
                restore_translator_window_placement_and_check_maximized(TRANSLATOR_WINDOW_TITLE);
            window_placement::reveal_remembered_window_after_first_frame(
                TRANSLATOR_WINDOW_TITLE,
                handle,
                want_max,
                live_dark,
                accent_after,
                cx,
            )
            .await;
        }
    })
    .detach();
}

fn hide_translator_window(wins: Rc<RefCell<OpenWindows>>, cx: &mut App) {
    let slot = wins.borrow().translator.clone();
    if let Some((handle, view)) = slot {
        let _ = handle.update(cx, |_, _, cx| {
            view.update(cx, |v, cx| v.hide_self(cx));
        });
    } else {
        save_translator_window_placement(TRANSLATOR_WINDOW_TITLE);
        let _ = hide_own_window_by_title(TRANSLATOR_WINDOW_TITLE);
    }
}

fn open_or_focus_todo(
    wins: Rc<RefCell<OpenWindows>>,
    view_name: Option<String>,
    task_id: Option<String>,
    dark: bool,
    accent: String,
    cx: &mut App,
) {
    if is_own_window_visible(QUICK_ADD_WINDOW_TITLE) {
        let _ = hide_own_window_by_title(QUICK_ADD_WINDOW_TITLE);
    }
    let live_dark = current_effective_dark_mode(dark);
    let live_accent = current_effective_accent_id(&accent);
    let has_target_task = task_id.as_deref().is_some_and(|s| !s.trim().is_empty());
    let existing = wins.borrow().todo.clone();
    if let Some((handle, view)) = existing {
        let target_view = view_name.clone();
        let target_task = task_id.clone();
        if handle
            .update(cx, |_, window, cx| {
                view.update(cx, |v, cx| v.switch_view(target_view, target_task, window, cx));
                // 显窗与聚焦统一交由 reveal_and_focus_own_window，严禁调用 window.activate_window()
            })
            .is_ok()
        {
            reveal_and_focus_own_window(TITLE_TODO);
            window_placement::sync_existing_window_color_and_backdrop(
                TITLE_TODO, handle, live_dark, &live_accent, false, cx,
            );
            if !has_target_task {
                let _ = handle.update(cx, |_, window, cx| {
                    view.update(cx, |v, cx| v.focus_quick_add(window, cx));
                });
            }
            return;
        }
        wins.borrow_mut().todo = None;
    }
    if wins.borrow().opening_todo {
        return;
    }
    wins.borrow_mut().opening_todo = true;

    let preview_compact = has_flag("--todo-compact");
    let preview_drawer = has_flag("--todo-drawer");
    let preview_more = has_flag("--todo-more");
    let preview_detail = has_flag("--todo-detail");
    let preview_select_first = has_flag("--select-first");
    let preview_popover = parse_flag_value("--todo-popover");
    let preview_theme = parse_flag_value("--todo-preview-theme");

    // 最小宽设为 330px，确保「保持在顶部 (Alt+向上)」画中画专注微窗可无阻收缩至 368×596 DIP
    let opts = build_app_window_options(TITLE_TODO, 1120.0, 720.0, 330.0, 420.0, cx);
    let accent_in_view = live_accent.clone();
    let accent_after = live_accent;
    let task = gpui_kit::open_window(opts, cx, move |window, cx| {
        theme_bridge::register_main_window_id(window.window_handle().window_id());
        window.on_window_should_close(cx, move |_window, _cx| {
            cleanup_own_window_backdrop_cache_by_title(TITLE_TODO);
            true
        });
        apply_gpui_theme(live_dark, &accent_in_view, Some(window), cx);
        cx.new(|cx| {
            let mut v = TodoAppView::new(view_name, task_id, live_dark, accent_in_view, window, cx);
            if preview_compact
                || preview_drawer
                || preview_more
                || preview_detail
                || preview_popover.is_some()
                || preview_theme.is_some()
            {
                v.apply_preview_flags(
                    preview_compact,
                    preview_drawer,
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
    let should_auto_focus_add = !has_target_task && !preview_detail && !preview_select_first;
    cx.spawn(async move |cx| {
        let res = task.await;
        let mut guard = wins.borrow_mut();
        guard.opening_todo = false;
        if let Ok(pair) = res {
            let (handle, view) = pair.clone();
            guard.todo = Some(pair);
            drop(guard);
            let _ = window_shell::register_main_window_hwnd_by_title(
                handle.window_id(),
                TITLE_TODO,
            );
            reveal_and_focus_own_window(TITLE_TODO);
            window_placement::sync_opened_window_color_profile_async(
                TITLE_TODO, handle, current_effective_dark_mode(dark), &accent_after, cx,
            );
            sync_own_window_backdrop_by_title_force(
                TITLE_TODO,
                current_effective_dark_mode(dark),
                current_surface_material(),
            );
            if should_auto_focus_add {
                cx.update(|cx| {
                    let _ = handle.update(cx, |_, window, cx| {
                        view.update(cx, |v, cx| v.focus_quick_add(window, cx));
                    });
                });
            }
        }
    })
    .detach();
}

fn open_or_focus_todo_quick_add(
    wins: Rc<RefCell<OpenWindows>>,
    view_name: Option<String>,
    dark: bool,
    accent: String,
    cx: &mut App,
) {
    let live_dark = current_effective_dark_mode(dark);
    let live_accent = current_effective_accent_id(&accent);
    let existing = wins.borrow().todo_quick_add.clone();
    if let Some((handle, view)) = existing {
        let cur_mat = current_surface_material();
        let accent_sync = live_accent.clone();
        let target_view = view_name.clone();
        let ok = handle
            .update(cx, |_, window, cx| {
                view.update(cx, |v, cx| {
                    v.sync_appearance_from_host(live_dark, accent_sync, cur_mat, cx);
                    v.on_shown(target_view, window, cx);
                });
            })
            .is_ok();
        if ok {
            let _ = place_and_focus_quick_add_centered(QUICK_ADD_WIDTH_DIP, QUICK_ADD_HEIGHT_DIP);
            window_placement::sync_existing_popup_color_and_backdrop(
                QUICK_ADD_WINDOW_TITLE, handle, live_dark, &live_accent, false, cx,
            );
            // PopUp 显窗与前台聚焦已由 place_and_focus_quick_add_centered 完成，禁止调 activate_window()
            // 避免 GPUI 异步消费 initial_placement 覆写尺寸/位置或注入假 Alt 键
            let _ = handle.update(cx, |_, window, cx| {
                view.update(cx, |v, cx| v.focus_input(window, cx));
            });
            return;
        }
        wins.borrow_mut().todo_quick_add = None;
    }
    if wins.borrow().opening_todo_quick_add {
        return;
    }
    wins.borrow_mut().opening_todo_quick_add = true;

    let initial_origin = predict_quick_add_origin_dip(QUICK_ADD_WIDTH_DIP, QUICK_ADD_HEIGHT_DIP);
    let opts = build_material_popup_options_for_anchor(
        QUICK_ADD_WINDOW_TITLE,
        QUICK_ADD_WIDTH_DIP,
        QUICK_ADD_HEIGHT_DIP,
        0,
        0,
        initial_origin,
        cx,
    );
    let accent_in_view = live_accent.clone();
    let accent_after = live_accent;
    let task = gpui_kit::open_window(opts, cx, move |window, cx| {
        window.on_window_should_close(cx, move |_window, _cx| {
            cleanup_own_window_backdrop_cache_by_title(QUICK_ADD_WINDOW_TITLE);
            true
        });
        apply_gpui_theme(live_dark, &accent_in_view, Some(window), cx);
        cx.new(|cx| TodoQuickAddView::new(view_name, live_dark, accent_in_view, window, cx))
    });
    cx.spawn(async move |cx| {
        let res = task.await;
        let mut guard = wins.borrow_mut();
        guard.opening_todo_quick_add = false;
        if let Ok((handle, view)) = res {
            guard.todo_quick_add = Some((handle, view.clone()));
            drop(guard);
            let _ = sync_own_popup_backdrop_by_title_force(
                QUICK_ADD_WINDOW_TITLE,
                current_effective_dark_mode(live_dark),
                current_surface_material(),
            );
            let _ = place_and_focus_quick_add_centered(QUICK_ADD_WIDTH_DIP, QUICK_ADD_HEIGHT_DIP);
            window_placement::sync_opened_window_color_profile_async(
                QUICK_ADD_WINDOW_TITLE, handle, current_effective_dark_mode(live_dark), &accent_after, cx,
            );
            cx.update(|cx| {
                let _ = handle.update(cx, |_, window, cx| {
                    view.update(cx, |v, cx| v.focus_input(window, cx));
                });
            });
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
    let live_dark = current_effective_dark_mode(dark);
    let live_accent = current_effective_accent_id(&accent);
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
            if window_shell::sync_color_profile_for_window_title(REMINDER_WINDOW_TITLE) {
                let _ = handle.update(cx, |_, window, cx| {
                    apply_gpui_theme(live_dark, &live_accent, Some(window), cx);
                });
            }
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
    let live_dark = current_effective_dark_mode(dark);
    let live_accent = current_effective_accent_id(&accent);
    let existing = wins.borrow().tray.clone();
    if let Some((handle, view)) = existing {
        if is_own_window_visible(TRAY_WINDOW_TITLE) {
            hide_own_window_by_title(TRAY_WINDOW_TITLE);
            return;
        }
        let invoker = anchor.invoker_dock_hwnd;
        let cur_mat = current_surface_material();
        let accent_for_sync = live_accent.clone();
        let mut target_h = TRAY_HEIGHT_DIP;
        let ok = handle
            .update(cx, |_, _window, cx| {
                view.update(cx, |v, cx| {
                    v.sync_appearance_from_host(live_dark, accent_for_sync, cur_mat, cx);
                    v.on_shown(invoker, cx);
                    target_h = v.desired_height_dip();
                });
            })
            .is_ok();
        if ok {
            // 先在隐藏态精确落位到新锚点坐标，再一次性显窗获焦并同步目标显示器 ICC/高对比度与 DWM 材质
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
            window_placement::sync_existing_popup_color_and_backdrop(
                TRAY_WINDOW_TITLE, handle, live_dark, &live_accent, false, cx,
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
    let initial_origin = predict_popup_origin_dip(
        anchor.anchor_x,
        anchor.anchor_y,
        anchor.work_left,
        anchor.work_top,
        anchor.work_right,
        anchor.work_bottom,
        TRAY_WIDTH_DIP,
        TRAY_HEIGHT_DIP,
        anchor.scale,
        true,
    );
    let opts = build_material_popup_options_for_anchor(
        TRAY_WINDOW_TITLE,
        TRAY_WIDTH_DIP,
        TRAY_HEIGHT_DIP,
        anchor.anchor_x,
        anchor.anchor_y,
        initial_origin,
        cx,
    );
    let accent_in_view = live_accent.clone();
    let accent_after = live_accent;
    let task = gpui_kit::open_window(opts, cx, move |window, cx| {
        window.on_window_should_close(cx, move |_window, _cx| {
            cleanup_own_window_backdrop_cache_by_title(TRAY_WINDOW_TITLE);
            true
        });
        apply_gpui_theme(live_dark, &accent_in_view, Some(window), cx);
        cx.new(|cx| TrayMenuView::new(live_dark, accent_in_view, invoker, window, cx))
    });
    cx.spawn(async move |cx| {
        let res = task.await;
        wins.borrow_mut().opening_tray = false;
        if let Ok((handle, view)) = res {
            wins.borrow_mut().tray = Some((handle, view.clone()));
            let mut target_h = TRAY_HEIGHT_DIP;
            cx.update(|cx| {
                let _ = handle.update(cx, |_, _, cx| {
                    view.update(cx, |v, cx| {
                        v.on_shown(invoker, cx);
                        target_h = v.desired_height_dip();
                    });
                });
            });
            let _ = sync_own_popup_backdrop_by_title_force(
                TRAY_WINDOW_TITLE,
                current_effective_dark_mode(live_dark),
                current_surface_material(),
            );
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
            window_placement::sync_opened_window_color_profile_async(
                TRAY_WINDOW_TITLE, handle, current_effective_dark_mode(live_dark), &accent_after, cx,
            );
        }
    })
    .detach();
}

fn hide_tray_window() {
    hide_own_window_by_title(TRAY_WINDOW_TITLE);
}

/// 在脱离 `AppCell` 借用栈的异步顶层完成超级面板隐藏态精准落位、材质刷新、首帧绘制等待与揭幕：
/// 彻底根治 `show: false` 建窗或 `AppCell` 内重入 `SetWindowPos` 导致的 150% DPI 首帧纯白屏 (`#FCFCFC`)。
#[allow(clippy::too_many_arguments)]
async fn place_and_reveal_superpanel_after_first_frame(
    handle: gpui_kit::AnyWindowHandle,
    view: gpui_kit::Entity<SuperPanelView>,
    anchor_x: i32,
    anchor_y: i32,
    dark: bool,
    accent: String,
    expected_gen: u64,
    force_backdrop: bool,
    cx: &mut gpui_kit::AsyncApp,
) {
    if SUPERPANEL_SHOW_GEN.load(Ordering::Acquire) != expected_gen {
        return;
    }
    let live_dark = current_effective_dark_mode(dark);
    let (live_wl, live_wt, live_wr, live_wb, live_scale) =
        cursor_or_point_monitor_work_and_scale(anchor_x, anchor_y);
    let _ = place_hidden_popup_window(
        SUPERPANEL_WINDOW_TITLE,
        anchor_x,
        anchor_y,
        live_wl,
        live_wt,
        live_wr,
        live_wb,
        SUPERPANEL_WIDTH_DIP,
        SUPERPANEL_HEIGHT_DIP,
        live_scale,
        false,
    );
    if force_backdrop {
        let _ = sync_own_popup_backdrop_by_title_force(
            SUPERPANEL_WINDOW_TITLE,
            live_dark,
            current_surface_material(),
        );
    } else {
        let _ = sync_own_popup_backdrop_by_title(
            SUPERPANEL_WINDOW_TITLE,
            live_dark,
            current_surface_material(),
        );
    }

    let revealed_once = Arc::new(AtomicBool::new(false));
    let revealed_cb = Arc::clone(&revealed_once);
    let view_cb = view.clone();
    let accent_cb = accent.clone();
    cx.update(|cx| {
        if SUPERPANEL_SHOW_GEN.load(Ordering::Acquire) != expected_gen {
            return;
        }
        let _ = handle.update(cx, |_, window, cx| {
            window.refresh();
            window.on_next_frame(move |_window, cx| {
                if revealed_cb.swap(true, Ordering::AcqRel) {
                    return;
                }
                let v_spawn = view_cb.clone();
                let ac_spawn = accent_cb.clone();
                cx.spawn(async move |cx| {
                    if SUPERPANEL_SHOW_GEN.load(Ordering::Acquire) != expected_gen {
                        return;
                    }
                    let _ = focus_popup_window_by_title(SUPERPANEL_WINDOW_TITLE);
                    cx.update(|cx| {
                        if SUPERPANEL_SHOW_GEN.load(Ordering::Acquire) != expected_gen {
                            return;
                        }
                        let _ = handle.update(cx, |_, window, cx| {
                            v_spawn.update(cx, |v, cx| v.on_revealed(window, cx));
                        });
                    });
                    window_placement::sync_opened_window_color_profile_async(
                        SUPERPANEL_WINDOW_TITLE,
                        handle,
                        live_dark,
                        &ac_spawn,
                        cx,
                    );
                })
                .detach();
            });
            // 同步驱动实体标脏，确保下一帧 100% 重绘并提交 DirectComposition SwapChain
            view.update(cx, |_, cx| cx.notify());
        });
    });

    // 90ms 兜底：若隐藏态未触发 VSync `on_next_frame`，立即显现并随后强制 `on_revealed` 刷帧
    cx.background_executor()
        .timer(Duration::from_millis(90))
        .await;
    if revealed_once.swap(true, Ordering::AcqRel) {
        return;
    }
    if SUPERPANEL_SHOW_GEN.load(Ordering::Acquire) != expected_gen {
        return;
    }
    let _ = focus_popup_window_by_title(SUPERPANEL_WINDOW_TITLE);
    cx.update(|cx| {
        if SUPERPANEL_SHOW_GEN.load(Ordering::Acquire) != expected_gen {
            return;
        }
        let _ = handle.update(cx, |_, window, cx| {
            view.update(cx, |v, cx| v.on_revealed(window, cx));
        });
    });
    window_placement::sync_opened_window_color_profile_async(
        SUPERPANEL_WINDOW_TITLE,
        handle,
        live_dark,
        &accent,
        cx,
    );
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
    let expected_gen = SUPERPANEL_SHOW_GEN.fetch_add(1, Ordering::AcqRel) + 1;
    let (mon_wl, mon_wt, mon_wr, mon_wb, mon_scale) =
        cursor_or_point_monitor_work_and_scale(anchor_x, anchor_y);
    let live_dark = current_effective_dark_mode(dark);
    let live_accent = current_effective_accent_id(&accent);
    let existing = wins.borrow().superpanel.clone();
    if let Some((handle, view)) = existing {
        let p_clone = payload.clone();
        let ac_sync = live_accent.clone();
        let cur_mat = current_surface_material();
        let ok = handle
            .update(cx, |_, window, cx| {
                view.update(cx, |v, cx| {
                    v.sync_appearance_from_host(live_dark, ac_sync, cur_mat, cx);
                    v.update_payload(p_clone, window, cx);
                });
            })
            .is_ok();
        if ok {
            // 严格脱离 &mut App (AppCell) 借用栈落位、首帧提交后再原地显现激活，0 裁切 0 白屏
            cx.spawn(async move |cx| {
                place_and_reveal_superpanel_after_first_frame(
                    handle,
                    view,
                    anchor_x,
                    anchor_y,
                    live_dark,
                    live_accent,
                    expected_gen,
                    false,
                    cx,
                )
                .await;
            })
            .detach();
            return;
        }
        wins.borrow_mut().superpanel = None;
    }
    if wins.borrow().opening_superpanel {
        return;
    }
    wins.borrow_mut().opening_superpanel = true;

    let initial_origin = predict_popup_origin_dip(
        anchor_x,
        anchor_y,
        mon_wl,
        mon_wt,
        mon_wr,
        mon_wb,
        SUPERPANEL_WIDTH_DIP,
        SUPERPANEL_HEIGHT_DIP,
        mon_scale,
        false,
    );
    let opts = build_material_popup_options_for_anchor(
        SUPERPANEL_WINDOW_TITLE,
        SUPERPANEL_WIDTH_DIP,
        SUPERPANEL_HEIGHT_DIP,
        anchor_x,
        anchor_y,
        initial_origin,
        cx,
    );
    let accent_in_view = live_accent.clone();
    let accent_after = live_accent;
    let task = gpui_kit::open_window(opts, cx, move |window, cx| {
        window.on_window_should_close(cx, move |_window, _cx| {
            cleanup_own_window_backdrop_cache_by_title(SUPERPANEL_WINDOW_TITLE);
            true
        });
        apply_gpui_theme(live_dark, &accent_in_view, Some(window), cx);
        cx.new(|cx| SuperPanelView::new(payload, live_dark, accent_in_view, window, cx))
    });
    cx.spawn(async move |cx| {
        let res = task.await;
        let pair_opt = {
            let mut guard = wins.borrow_mut();
            guard.opening_superpanel = false;
            if let Ok((handle, view)) = res {
                guard.superpanel = Some((handle, view.clone()));
                Some((handle, view))
            } else {
                None
            }
        };
        if let Some((handle, view)) = pair_opt {
            place_and_reveal_superpanel_after_first_frame(
                handle,
                view,
                anchor_x,
                anchor_y,
                live_dark,
                accent_after,
                expected_gen,
                true,
                cx,
            )
            .await;
        }
    })
    .detach();
}

fn hide_superpanel_window() {
    SUPERPANEL_SHOW_GEN.fetch_add(1, Ordering::AcqRel);
    if crate::host_router::is_ipc_connected() {
        tools3000_ipc_client::emit_event("superpanel", "hidden", serde_json::json!({}));
    }
    hide_own_window_by_title(SUPERPANEL_WINDOW_TITLE);
}

/// 将 JSON 载荷写入纯 Rust 原生待办引擎（支持 --quick-add-json 5ms 无头模式与 GPUI 存活态管道直写）
fn execute_quick_add_todo_json(payload: &Value) -> Result<(), String> {
    let title = payload
        .get("title")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if title.is_empty() {
        return Err("task_title_empty".to_string());
    }
    let params = tools3000_todo_engine::QuickAddParams {
        title,
        list_id: payload
            .get("listId")
            .and_then(Value::as_str)
            .unwrap_or("my_day")
            .to_string(),
        note: payload
            .get("note")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        important: payload
            .get("important")
            .and_then(Value::as_bool)
            .unwrap_or(false),
        in_my_day: payload
            .get("inMyDay")
            .and_then(Value::as_bool)
            .unwrap_or(true),
        due_date: payload
            .get("dueDate")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        reminder_at: payload
            .get("reminderAt")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        assignee: payload
            .get("assignee")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        attached_path: payload
            .get("attachedPath")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        source_app: payload
            .get("sourceApp")
            .and_then(Value::as_str)
            .unwrap_or("")
            .to_string(),
        ..Default::default()
    };
    let mut store =
        tools3000_todo_engine::TodoStore::open(tools3000_todo_engine::TodoStore::default_data_dir())?;
    let _ = store.add_task(params)?;
    Ok(())
}

/// 对齐 Issue #498 关机次序：在进程启动最早期注册关机优先级 `0x300 | SHUTDOWN_NORETRY`，
/// 让 `Tools3000_GpuiHost.exe` 确定性先于主进程 `Tools3000.exe (0x280)` 干净退场。
fn register_shutdown_priority() {
    const GPUI_HOST_SHUTDOWN_LEVEL: u32 = 0x300;
    const SHUTDOWN_NORETRY_FLAG: u32 = 0x0000_0001;
    #[link(name = "kernel32")]
    unsafe extern "system" {
        fn SetProcessShutdownParameters(dwlevel: u32, dwflags: u32) -> i32;
    }
    unsafe {
        let _ = SetProcessShutdownParameters(GPUI_HOST_SHUTDOWN_LEVEL, SHUTDOWN_NORETRY_FLAG);
    }
}

fn main() {
    register_shutdown_priority();

    // 5ms 无头零 GPU 快捷入待办模式（当 GPUI 宿主已退场归 0 MB 时供动作流/超级面板瞬时写库不拉起界面）
    if let Some(raw_json) = parse_flag_value("--quick-add-json") {
        let ok = serde_json::from_str::<Value>(&raw_json)
            .map_err(|e| e.to_string())
            .and_then(|v| execute_quick_add_todo_json(&v))
            .is_ok();
        std::process::exit(if ok { 0 } else { 1 });
    }

    let probe_only = has_flag("--probe-diagnostics");
    let (gpu_report, warp_applied) = if probe_only {
        configure_gpu_fallback_before_app_start()
    } else {
        configure_gpu_fallback_fast_before_app_start()
    };
    let diag = GpuiHostDiagnostics {
        engine: "gpui",
        gpui_version: "0.3.0",
        gpui_kit_version: "0.13.0",
        pid: std::process::id(),
        working_set_mb: current_working_set_mb(),
        gpu: gpu_report,
        warp_env_hint_applied: warp_applied,
        bundled_font_loaded: None,
    };

    if probe_only {
        if let Ok(json) = serde_json::to_string_pretty(&diag) {
            println!("{json}");
        }
        return;
    }

    // Multi-Call 独立角色分流：`--role clipboard` / `--standalone=clipboard` 仅启动剪贴板精简进程
    let raw_args: Vec<String> = std::env::args().collect();
    if let Some(clip_cfg) = views::clipboard::role_host::resolve_clipboard_role_config_from_args(&raw_args) {
        views::clipboard::role_host::run_clipboard_role_app(clip_cfg, diag);
        return;
    }

    let rx = init_command_channel();
    let standalone = parse_standalone_mode();
    let pipe_outcome = try_connect_parent_pipe_detailed(&diag);
    let boot_action = resolve_gpui_host_boot_action(
        &pipe_outcome,
        standalone.as_deref(),
        sibling_main_exe_path().is_some(),
    );
    let (ipc_ok, initial_open_mode) = match boot_action {
        GpuiHostBootAction::HostedIpc => (true, "ipc".to_string()),
        GpuiHostBootAction::FailClosedExit(reason) => {
            write_boot_failure_diagnostic(&reason);
            std::process::exit(2);
        }
        GpuiHostBootAction::ForwardToMainExe => {
            if try_forward_launch_sibling_main_exe() {
                return;
            }
            write_boot_failure_diagnostic("direct launch forward to sibling Tools3000.exe failed");
            std::process::exit(3);
        }
        GpuiHostBootAction::Standalone(mode) => (false, mode),
    };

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
    if let Some(lang_flag) = parse_flag_value("--lang") {
        let _ = crate::i18n::set_locale_state(&lang_flag, None, None, None, None);
    }

    gpui_kit::application()
        .with_assets(Tools3000Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            // 依赖倒置：注入全窗口 DWM 材质同步回调与外部写入缓存校准回调，保持 color_management <- theme_bridge <- window_shell 单向 DAG
            theme_bridge::register_backdrop_sync_hook(window_shell::sync_all_app_windows_backdrop);
            theme_bridge::register_external_backdrop_mode_hook(
                window_shell::record_main_windows_external_dwm_backdrop_mode,
            );
            if ipc_ok {
                // 托管宿主模式必须显式退出，严禁在用户关闭最后一个 GPUI 窗口时误杀常驻宿主进程
                cx.set_quit_mode(QuitMode::Explicit);
            }
            apply_gpui_theme(initial_dark, &initial_accent, None, cx);

            // 方案 B 本地白嫖：若主机已安装思源黑体 / 鸿蒙黑体则 0 磁盘 I/O 直接复用；
            // 仅在未安装（如干净虚拟机/普通终端机）时后台无阻塞读取内置 1.1MB 思源黑体并热刷新全部窗口字体
            if !has_preferred_cjk_font_installed(cx) {
                cx.spawn(async move |cx| {
                    let loaded = cx
                        .background_executor()
                        .spawn(async { read_bundled_font_bytes() })
                        .await;
                    if let Some((_path, bytes)) = loaded {
                        cx.update(|cx| register_bundled_font_bytes(cx, bytes));
                    }
                })
                .detach();
            }

            let wins = Rc::new(RefCell::new(OpenWindows::default()));
            // 连上主进程管道后第一时间同步一次语言/主题/自定义语言包，确保任意首个打开的窗口（含托盘/搜索/待办/QuickLook）首帧即正确语种与 RTL
            if ipc_ok && parse_flag_value("--lang").is_none() {
                tools3000_ipc_client::call_rpc("settings", "general.getSettings", json!({}), move |val| {
                    let lang = val.get("language").and_then(Value::as_str).map(|s| s.to_string());
                    let resolved = val.get("resolvedLanguage").and_then(Value::as_str).map(|s| s.to_string());
                    let pack_id = val.get("activeCustomPackId").and_then(Value::as_str).map(|s| s.to_string());
                    let is_rtl = val.get("isRtl").and_then(Value::as_bool);
                    let dark = host_router::parse_effective_dark(&val);
                    let accent = val.get("accentColor").and_then(Value::as_str).map(|s| s.to_string());
                    let mat = val.get("surfaceMaterial").and_then(Value::as_str).map(|s| s.to_string());
                    let ui_scale = val.get("uiScale").and_then(Value::as_str).map(|s| s.to_string());
                    host_router::push_host_command(HostUiCommand::SetAppearance {
                        dark,
                        accent,
                        surface_material: mat,
                        ui_scale,
                        lang,
                        resolved_lang: resolved,
                        active_custom_pack_id: pack_id,
                        is_rtl,
                    });
                });
            }
            // 冷启动立即探测主显示器 ICC / ACM / HDR 色彩管线（普通 sRGB 与 ACM/HDR 零开销直通）
            color_management::sync_to_primary_monitor();
            {
                let wins_closed = wins.clone();
                cx.on_window_closed(move |_cx, closed_id| {
                    let (is_settings, is_translator) = {
                        let g = wins_closed.borrow();
                        (
                            g.settings
                                .as_ref()
                                .map(|(h, _)| h.window_id() == closed_id)
                                .unwrap_or(false),
                            g.translator
                                .as_ref()
                                .map(|(h, _)| h.window_id() == closed_id)
                                .unwrap_or(false),
                        )
                    };
                    if is_settings {
                        save_settings_window_placement(TITLE_SETTINGS);
                        // 设置窗关闭立即回收进程级缩略图与工作区图标解码缓存，防止关窗后静态位图滞留堆内存
                        SettingsAppView::clear_all_settings_static_caches();
                    }
                    if is_translator {
                        save_translator_window_placement(TRANSLATOR_WINDOW_TITLE);
                    }
                    window_shell::unregister_main_window_hwnd(closed_id);
                    wins_closed.borrow_mut().clear_closed(closed_id);
                })
                .detach();
            }
            let open_mode = initial_open_mode.clone();

            let initial_page = parse_flag_value("--page");
            let initial_sub_tab = parse_flag_value("--sub-tab");
            let initial_query = parse_flag_value("--query");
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
                "todo-quick-add" => {
                    open_or_focus_todo_quick_add(
                        wins.clone(),
                        initial_todo_view,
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
                    open_or_focus_search(wins.clone(), initial_query.clone(), None, false, initial_dark, initial_accent.clone(), cx);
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
                            scale: 0.0,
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
                "quicklook" => {
                    let ql_path = parse_flag_value("--quicklook")
                        .or_else(|| parse_flag_value("--file"))
                        .unwrap_or_default();
                    open_or_focus_quicklook(
                        wins.clone(),
                        ql_path,
                        false,
                        initial_dark,
                        initial_accent.clone(),
                        cx,
                    );
                }
                "translator" => {
                    let init_text = parse_flag_value("--text");
                    let auto_tr = init_text.is_some();
                    open_or_focus_translator(
                        wins.clone(),
                        init_text,
                        auto_tr,
                        false,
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
                        initial_sub_tab.clone(),
                        initial_dark,
                        initial_accent.clone(),
                        cx,
                    );
                    open_or_focus_todo(wins.clone(), None, None, initial_dark, initial_accent.clone(), cx);
                    open_or_focus_search(wins.clone(), initial_query.clone(), None, false, initial_dark, initial_accent.clone(), cx);
                }
                "ipc" => {
                    // 托管模式静默就绪等待主进程下发窗口指令
                }
                _ => {
                    open_or_focus_settings(
                        wins.clone(),
                        diag.clone(),
                        initial_page.clone(),
                        initial_sub_tab.clone(),
                        initial_dark,
                        initial_accent.clone(),
                        cx,
                    );
                }
            }

            let diag_loop = diag.clone();
            let mut cur_dark = initial_dark;
            let mut cur_accent = initial_accent.clone();
            let mem_cfg = Rc::new(RefCell::new(GpuiMemoryConfig::default()));

            // 启动后台零开销显示器息屏监听线程 (#367)
            power_monitor::start_display_power_monitor();

            // 后台 5 秒周期四级内存治理巡检协程（极零 CPU 开销）
            {
                let wins_gov = wins.clone();
                let mem_gov = mem_cfg.clone();
                cx.spawn(async move |cx| loop {
                    cx.background_executor().timer(Duration::from_secs(5)).await;
                    let cfg_snap = *mem_gov.borrow();
                    let w = wins_gov.clone();
                    let exited = cx
                        .update(|cx| run_memory_governance_tick(&w, cfg_snap, ipc_ok, cx));
                    if exited {
                        break;
                    }
                })
                .detach();
            }

            let mem_loop = mem_cfg.clone();
            let rx_shared = Arc::new(Mutex::new(rx));
            // 零轮询事件驱动主指令泵：后台线程阻塞等待 mpsc::recv()，管道到达 <0.1ms 瞬间唤醒
            cx.spawn(async move |cx| {
                loop {
                    let rx_bg = rx_shared.clone();
                    let batch = cx
                        .background_executor()
                        .spawn(async move {
                            let Ok(guard) = rx_bg.lock() else {
                                return Vec::new();
                            };
                            let Ok(first) = guard.recv() else {
                                return Vec::new();
                            };
                            let mut items = vec![first];
                            while let Ok(next) = guard.try_recv() {
                                items.push(next);
                            }
                            items
                        })
                        .await;
                    if batch.is_empty() {
                        break;
                    }
                    let search_fg_or_visible = {
                        let mut g = wins.borrow_mut();
                        g.sync_search_fields_from_gate();
                        g.search_desired_visible
                            || is_own_window_visible(TITLE_SEARCH)
                            || is_search_window_foreground_on_current_desktop(TITLE_SEARCH)
                    };
                    let batch = coalesce_search_toggle_batch(batch, search_fg_or_visible);
                    for cmd in batch {
                        match cmd {
                            HostUiCommand::ShowSettings { page, sub_tab } => {
                                let w = wins.clone();
                                w.borrow_mut().mark_active();
                                let d = diag_loop.clone();
                                let a = cur_accent.clone();
                                let dk = cur_dark;
                                cx.update(|cx| {
                                    open_or_focus_settings(w, d, page, sub_tab, dk, a, cx);
                                });
                            }
                            HostUiCommand::ShowSearch {
                                initial_query,
                                folder_scope,
                                is_toggle,
                            } => {
                                let w = wins.clone();
                                w.borrow_mut().mark_active();
                                let a = cur_accent.clone();
                                let dk = cur_dark;
                                cx.update(|cx| {
                                    open_or_focus_search(w, initial_query, folder_scope, is_toggle, dk, a, cx);
                                });
                            }
                            HostUiCommand::ShowTodo { view, task_id } => {
                                let w = wins.clone();
                                w.borrow_mut().mark_active();
                                let a = cur_accent.clone();
                                let dk = cur_dark;
                                cx.update(|cx| {
                                    open_or_focus_todo(w, view, task_id, dk, a, cx);
                                });
                            }
                            HostUiCommand::ShowTodoQuickAdd { view } => {
                                let w = wins.clone();
                                w.borrow_mut().mark_active();
                                let a = cur_accent.clone();
                                let dk = cur_dark;
                                cx.update(|cx| {
                                    open_or_focus_todo_quick_add(w, view, dk, a, cx);
                                });
                            }
                            HostUiCommand::ShowTodoReminder { payload } => {
                                let w = wins.clone();
                                w.borrow_mut().mark_active();
                                let a = cur_accent.clone();
                                let dk = cur_dark;
                                cx.update(|cx| {
                                    show_todo_reminder_window(w, payload, dk, a, cx);
                                });
                            }
                            HostUiCommand::ReloadTodo => {
                                let w = wins.clone();
                                cx.update(|cx| {
                                    let todo_slot = w.borrow().todo.clone();
                                    if let Some((h, v)) = todo_slot {
                                        let _ = h.update(cx, |_, _, cx| {
                                            v.update(cx, |view, cx| view.reload_store(cx));
                                        });
                                    }
                                });
                            }
                            HostUiCommand::QuickAddTodo { payload } => {
                                if execute_quick_add_todo_json(&payload).is_ok() {
                                    let w = wins.clone();
                                    cx.update(|cx| {
                                        let todo_slot = w.borrow().todo.clone();
                                        if let Some((h, v)) = todo_slot {
                                            let _ = h.update(cx, |_, _, cx| {
                                                v.update(cx, |view, cx| view.reload_store(cx));
                                            });
                                        }
                                    });
                                }
                            }
                            HostUiCommand::ToggleTray { anchor } => {
                                let w = wins.clone();
                                w.borrow_mut().mark_active();
                                let a = cur_accent.clone();
                                let dk = cur_dark;
                                cx.update(|cx| {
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
                                w.borrow_mut().mark_active();
                                let a = cur_accent.clone();
                                let dk = cur_dark;
                                cx.update(|cx| {
                                    show_superpanel_window(w, anchor_x, anchor_y, payload, dk, a, cx);
                                });
                            }
                            HostUiCommand::HideSuperPanel => {
                                hide_superpanel_window();
                            }
                            HostUiCommand::ShowQuickLook { path, preview_only } => {
                                let w = wins.clone();
                                w.borrow_mut().mark_active();
                                let a = cur_accent.clone();
                                let dk = cur_dark;
                                cx.update(|cx| {
                                    open_or_focus_quicklook(w, path, preview_only, dk, a, cx);
                                });
                            }
                            HostUiCommand::HideQuickLook => {
                                let w = wins.clone();
                                cx.update(|cx| {
                                    hide_quicklook_window(w, cx);
                                });
                            }
                            HostUiCommand::StepQuickLookSibling { delta } => {
                                let w = wins.clone();
                                cx.update(|cx| {
                                    let slot = w.borrow().quicklook.clone();
                                    if let Some((h, v)) = slot {
                                        let _ = h.update(cx, |_, _, cx| {
                                            v.update(cx, |view, cx| view.step_sibling(delta, cx));
                                        });
                                    }
                                });
                            }
                            HostUiCommand::ShowTranslator {
                                initial_text,
                                auto_translate,
                            } => {
                                let w = wins.clone();
                                w.borrow_mut().mark_active();
                                let a = cur_accent.clone();
                                let dk = cur_dark;
                                cx.update(|cx| {
                                    open_or_focus_translator(
                                        w,
                                        initial_text,
                                        auto_translate,
                                        false,
                                        dk,
                                        a,
                                        cx,
                                    );
                                });
                            }
                            HostUiCommand::ToggleTranslator {
                                initial_text,
                                auto_translate,
                            } => {
                                let w = wins.clone();
                                w.borrow_mut().mark_active();
                                let a = cur_accent.clone();
                                let dk = cur_dark;
                                cx.update(|cx| {
                                    open_or_focus_translator(
                                        w,
                                        initial_text,
                                        auto_translate,
                                        true,
                                        dk,
                                        a,
                                        cx,
                                    );
                                });
                            }
                            HostUiCommand::HideTranslator => {
                                let w = wins.clone();
                                cx.update(|cx| {
                                    hide_translator_window(w, cx);
                                });
                            }
                            HostUiCommand::HostEvent { event, payload } => {
                                let w = wins.clone();
                                cx.update(|cx| {
                                    let tray_slot = w.borrow().tray.clone();
                                    let settings_slot = w.borrow().settings.clone();
                                    let search_slot = w.borrow().search.clone();
                                    let translator_slot = w.borrow().translator.clone();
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
                                    if let Some((h, v)) = translator_slot {
                                        let ev = event.clone();
                                        let pl = payload.clone();
                                        let _ = h.update(cx, |_, _, cx| {
                                            v.update(cx, |view, cx| view.handle_host_event(&ev, &pl, cx));
                                        });
                                    }
                                });
                            }
                            HostUiCommand::SetAppearance {
                                dark,
                                accent,
                                surface_material,
                                ui_scale,
                                lang,
                                resolved_lang,
                                active_custom_pack_id,
                                is_rtl,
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
                                let mut lang_changed = false;
                                if lang.is_some() || resolved_lang.is_some() || is_rtl.is_some() || active_custom_pack_id.is_some() {
                                    let cfg_tag = lang
                                        .as_deref()
                                        .map(str::trim)
                                        .filter(|s| !s.is_empty())
                                        .unwrap_or("auto");
                                    let empty_overrides = if active_custom_pack_id
                                        .as_deref()
                                        .map(|s| s.trim().is_empty())
                                        .unwrap_or(false)
                                    {
                                        Some(std::collections::HashMap::new())
                                    } else {
                                        None
                                    };
                                    lang_changed = crate::i18n::set_locale_state(
                                        cfg_tag,
                                        resolved_lang.as_deref(),
                                        is_rtl,
                                        active_custom_pack_id.as_deref(),
                                        empty_overrides,
                                    );
                                    // 异步按需拉取当前自定义语言包或官方覆盖包的 UI 覆盖层，命中后通过 Send 通道热刷新全 7 窗
                                    if host_router::is_ipc_connected() {
                                        let pack_req = active_custom_pack_id
                                            .as_deref()
                                            .map(str::trim)
                                            .filter(|s| !s.is_empty())
                                            .map(|id| json!({ "id": id }))
                                            .unwrap_or_else(|| json!({}));
                                        tools3000_ipc_client::call_rpc(
                                            "settings",
                                            "i18n.getCustomPackPayload",
                                            pack_req,
                                            move |resp| {
                                                let found = resp.get("found").and_then(Value::as_bool).unwrap_or(false);
                                                let pid = resp.get("id").and_then(Value::as_str).unwrap_or("").to_string();
                                                let rtl_ov = resp
                                                    .pointer("/meta/dir")
                                                    .and_then(Value::as_str)
                                                    .map(|d| d.eq_ignore_ascii_case("rtl"));
                                                let mut map = std::collections::HashMap::new();
                                                if found
                                                    && let Some(ui_obj) = resp.get("ui").and_then(Value::as_object) {
                                                        for (k, v) in ui_obj {
                                                            if let Some(s) = v.as_str() {
                                                                map.insert(k.clone(), s.to_string());
                                                            }
                                                        }
                                                    }
                                                let changed = crate::i18n::apply_custom_overrides(
                                                    if found { &pid } else { "" },
                                                    if found { rtl_ov } else { None },
                                                    map,
                                                );
                                                if changed {
                                                    host_router::push_host_command(HostUiCommand::RefreshLocale);
                                                }
                                            },
                                        );
                                    }
                                }
                                let dk = cur_dark;
                                let ac = cur_accent.clone();
                                let cur_mat = current_surface_material();
                                let lg = lang.clone();
                                let sc = ui_scale.clone();
                                let w = wins.clone();
                                cx.update(|cx| {
                                    let scale_changed = sc.is_some();
                                    if let Some(ref scale_pref) = sc {
                                        crate::theme_bridge::apply_appearance_ui_scale_update(
                                            scale_pref,
                                            None,
                                            cx,
                                        );
                                    }
                                    // 仅触发唯一一次全局主题与 2 阶段零闪烁 DWM 同步；
                                    // 各子视图仅同步本地状态字段，彻底杜绝 9 连重刷与透明弹窗被误改 DWM 材质！
                                    apply_gpui_theme(dk, &ac, None, cx);
                                    if lang_changed {
                                        sync_theme_font_for_current_locale(cx);
                                    }
                                    let need_notify = lang_changed || scale_changed;
                                    let settings_slot = w.borrow().settings.clone();
                                    let search_slot = w.borrow().search.clone();
                                    let todo_slot = w.borrow().todo.clone();
                                    let todo_qa_slot = w.borrow().todo_quick_add.clone();
                                    let reminder_slot = w.borrow().reminder.clone();
                                    let tray_slot = w.borrow().tray.clone();
                                    let super_slot = w.borrow().superpanel.clone();
                                    let ql_slot = w.borrow().quicklook.clone();
                                    let translator_slot = w.borrow().translator.clone();
                                    let clipboard_state = Rc::clone(&w.borrow().clipboard_state);
                                    if let Some((h, v)) = settings_slot {
                                        let _ = h.update(cx, |_, win, cx| {
                                            crate::theme_bridge::sync_window_rem_size(win);
                                            v.update(cx, |view, cx| {
                                                view.sync_appearance_from_host(dk, ac.clone(), cur_mat, cx);
                                                if let Some(ref lang_tag) = lg {
                                                    view.apply_language_tag(lang_tag, cx);
                                                } else if need_notify {
                                                    cx.notify();
                                                }
                                            });
                                        });
                                    }
                                    if let Some((h, v)) = search_slot {
                                        let _ = h.update(cx, |_, win, cx| {
                                            crate::theme_bridge::sync_window_rem_size(win);
                                            v.update(cx, |view, cx| {
                                                view.sync_appearance_from_host(dk, ac.clone(), cur_mat, cx);
                                                if need_notify { cx.notify(); }
                                            });
                                        });
                                    }
                                    if let Some((h, v)) = todo_slot {
                                        let _ = h.update(cx, |_, win, cx| {
                                            crate::theme_bridge::sync_window_rem_size(win);
                                            v.update(cx, |view, cx| {
                                                view.sync_appearance_from_host(dk, ac.clone(), cur_mat, cx);
                                                if need_notify { cx.notify(); }
                                            });
                                        });
                                    }
                                    if let Some((h, v)) = todo_qa_slot {
                                        let _ = h.update(cx, |_, win, cx| {
                                            crate::theme_bridge::sync_window_rem_size(win);
                                            v.update(cx, |view, cx| {
                                                view.sync_appearance_from_host(dk, ac.clone(), cur_mat, cx);
                                                if need_notify { cx.notify(); }
                                            });
                                        });
                                    }
                                    if let Some((h, v)) = reminder_slot {
                                        let _ = h.update(cx, |_, win, cx| {
                                            crate::theme_bridge::sync_window_rem_size(win);
                                            v.update(cx, |view, cx| {
                                                view.sync_appearance_from_host(dk, ac.clone(), cur_mat, cx);
                                                if need_notify { cx.notify(); }
                                            });
                                        });
                                    }
                                    if let Some((h, v)) = tray_slot {
                                        let _ = h.update(cx, |_, win, cx| {
                                            crate::theme_bridge::sync_window_rem_size(win);
                                            v.update(cx, |view, cx| {
                                                view.sync_appearance_from_host(dk, ac.clone(), cur_mat, cx);
                                                if need_notify { cx.notify(); }
                                            });
                                        });
                                    }
                                    if let Some((h, v)) = super_slot {
                                        let _ = h.update(cx, |_, win, cx| {
                                            crate::theme_bridge::sync_window_rem_size(win);
                                            v.update(cx, |view, cx| {
                                                view.sync_appearance_from_host(dk, ac.clone(), cur_mat, cx);
                                                if need_notify { cx.notify(); }
                                            });
                                        });
                                    }
                                    if let Some((h, v)) = ql_slot {
                                        let _ = h.update(cx, |_, win, cx| {
                                            crate::theme_bridge::sync_window_rem_size(win);
                                            v.update(cx, |view, cx| {
                                                view.sync_appearance_from_host(dk, ac.clone(), cur_mat, cx);
                                                if need_notify { cx.notify(); }
                                            });
                                        });
                                    }
                                    if let Some((h, v)) = translator_slot {
                                        let _ = h.update(cx, |_, win, cx| {
                                            crate::theme_bridge::sync_window_rem_size(win);
                                            v.update(cx, |view, cx| {
                                                view.sync_appearance_from_host(dk, ac.clone(), cur_mat, cx);
                                                if need_notify { cx.notify(); }
                                            });
                                        });
                                    }
                                    views::clipboard::role_host::sync_clipboard_appearance_from_host(
                                        &clipboard_state,
                                        dk,
                                        &ac,
                                        lg.as_deref(),
                                        cx,
                                    );
                                });
                            }
                            HostUiCommand::CapabilitiesChanged(caps) => {
                                let dk = cur_dark;
                                let ac = cur_accent.clone();
                                let w = wins.clone();
                                cx.update(|cx| {
                                    theme_bridge::refresh_on_capabilities_changed(&caps, dk, &ac, cx);
                                    let cur_mat = current_surface_material();
                                    let slots = w.borrow();
                                    if let Some((h, v)) = slots.settings.clone() {
                                        let _ = h.update(cx, |_, _, cx| {
                                            v.update(cx, |view, cx| {
                                                view.sync_appearance_from_host(dk, ac.clone(), cur_mat, cx);
                                                cx.notify();
                                            });
                                        });
                                    }
                                    views::clipboard::role_host::sync_clipboard_appearance_from_host(
                                        &slots.clipboard_state,
                                        dk,
                                        &ac,
                                        None,
                                        cx,
                                    );
                                });
                            }
                            HostUiCommand::ShowWorkflowApproval { payload } => {
                                let w = wins.clone();
                                w.borrow_mut().mark_active();
                                let existing_settings = w.borrow().settings.clone();
                                let dk = cur_dark;
                                let ac = cur_accent.clone();
                                let dg = diag.clone();
                                cx.update(|cx| {
                                    if let Some((h, v)) = existing_settings {
                                        let was_visible = is_own_window_visible(TITLE_SETTINGS);
                                        let _ = h.update(cx, |_, _, cx| {
                                            v.update(cx, |view, cx| {
                                                view.enqueue_workflow_approval_payload(payload, cx);
                                            });
                                        });
                                        if !was_visible {
                                            let (_restored, want_max) =
                                                restore_settings_window_placement_and_check_maximized(
                                                    TITLE_SETTINGS,
                                                );
                                            reveal_and_focus_own_window_with_maximize(
                                                TITLE_SETTINGS,
                                                want_max,
                                            );
                                        } else {
                                            reveal_and_focus_own_window(TITLE_SETTINGS);
                                        }
                                    } else {
                                        w.borrow_mut().pending_workflow_approval = Some(payload);
                                        open_or_focus_settings(
                                            w,
                                            dg,
                                            Some("workflows".into()),
                                            None,
                                            dk,
                                            ac,
                                            cx,
                                        );
                                    }
                                });
                            }
                            HostUiCommand::Clipboard(clip_cmd) => {
                                let w = wins.clone();
                                let is_show = matches!(
                                    clip_cmd,
                                    views::clipboard::role_host::ClipboardHostCommand::Show(_)
                                );
                                if is_show {
                                    w.borrow_mut().mark_active();
                                    w.borrow_mut().clipboard_hidden_since = None;
                                }
                                let clip_state = Rc::clone(&w.borrow().clipboard_state);
                                cx.update(|cx| {
                                    if views::clipboard::role_host::apply_clipboard_host_command(
                                        clip_state,
                                        clip_cmd,
                                        false,
                                        cx,
                                    ) {
                                        cx.quit();
                                    }
                                });
                            }
                            HostUiCommand::RefreshLocale => {
                                let w = wins.clone();
                                cx.update(|cx| {
                                    sync_theme_font_for_current_locale(cx);
                                    let slots = w.borrow();
                                    if let Some((h, v)) = slots.settings.clone() {
                                        let _ = h.update(cx, |_, _, cx| v.update(cx, |_, cx| cx.notify()));
                                    }
                                    if let Some((h, v)) = slots.search.clone() {
                                        let _ = h.update(cx, |_, _, cx| v.update(cx, |_, cx| cx.notify()));
                                    }
                                    if let Some((h, v)) = slots.todo.clone() {
                                        let _ = h.update(cx, |_, _, cx| v.update(cx, |_, cx| cx.notify()));
                                    }
                                    if let Some((h, v)) = slots.todo_quick_add.clone() {
                                        let _ = h.update(cx, |_, _, cx| v.update(cx, |_, cx| cx.notify()));
                                    }
                                    if let Some((h, v)) = slots.reminder.clone() {
                                        let _ = h.update(cx, |_, _, cx| v.update(cx, |_, cx| cx.notify()));
                                    }
                                    if let Some((h, v)) = slots.tray.clone() {
                                        let _ = h.update(cx, |_, _, cx| v.update(cx, |_, cx| cx.notify()));
                                    }
                                    if let Some((h, v)) = slots.superpanel.clone() {
                                        let _ = h.update(cx, |_, _, cx| v.update(cx, |_, cx| cx.notify()));
                                    }
                                    if let Some((h, v)) = slots.quicklook.clone() {
                                        let _ = h.update(cx, |_, _, cx| v.update(cx, |_, cx| cx.notify()));
                                    }
                                    if let Some((h, v)) = slots.translator.clone() {
                                        let _ = h.update(cx, |_, _, cx| v.update(cx, |_, cx| cx.notify()));
                                    }
                                    if let Some((h, v)) = slots.clipboard_state.borrow().window.clone() {
                                        let _ = h.update(cx, |_, _, cx| v.update(cx, |_, cx| cx.notify()));
                                    }
                                });
                            }
                            HostUiCommand::SetMemoryPolicy {
                                policy,
                                keep_search_resident,
                                is_hdd,
                            } => {
                                let mut g = mem_loop.borrow_mut();
                                g.policy = GpuiMemoryPolicy::from_id_or_default(&policy, g.memory_tier);
                                g.keep_search_resident = keep_search_resident;
                                g.is_hdd = is_hdd;
                                crate::memory_governor::set_host_is_hdd(is_hdd);
                            }
                            HostUiCommand::TrimMemory => {
                                let w = wins.clone();
                                let cfg_snap = *mem_loop.borrow();
                                cx.update(|cx| {
                                    run_explicit_memory_trim(&w, cfg_snap, cx);
                                });
                            }
                            HostUiCommand::Shutdown => {
                                cx.update(|cx| cx.quit());
                                return;
                            }
                        }
                    }
                }
            })
            .detach();
        });
}
