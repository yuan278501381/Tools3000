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
mod host_router;
mod i18n;
mod ipc_errors;
mod memory_governor;
mod theme_bridge;
mod typography;
mod ui_primitives;
mod views;
mod window_shell;

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::{AnyWindowHandle, App, AppContext as _, Entity, QuitMode, WindowId};
use serde_json::{json, Value};

use crate::assets_icons::Tools3000Assets;
use crate::host_router::{
    init_command_channel, try_connect_parent_pipe, HostUiCommand, TrayAnchorSpec,
};
use crate::memory_governor::{
    announce_graceful_idle_exit, trim_own_working_set, GpuiMemoryConfig, GpuiMemoryPolicy,
    REMINDER_IDLE_DESTROY_SECS,
};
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
use crate::views::todo::kanban_window::{KanbanAppView, KANBAN_WINDOW_TITLE};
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
use crate::window_shell::{
    build_app_window_options, build_floating_popup_options,
    build_material_popup_options_for_anchor, build_search_window_options,
    build_settings_window_options, cleanup_own_window_backdrop_cache_by_title,
    configure_gpu_fallback_before_app_start, configure_gpu_fallback_fast_before_app_start,
    current_working_set_mb, cursor_or_point_monitor_work_and_scale, find_own_window_hwnd_u64,
    hide_own_window_by_title, is_own_window_visible, is_search_window_foreground_on_current_desktop,
    place_and_focus_popup_window, place_bottom_right_toast_window, predict_popup_origin_dip,
    restore_search_window_placement_and_check_maximized,
    restore_settings_window_placement_and_check_maximized, reveal_and_focus_own_window,
    reveal_and_focus_own_window_with_maximize, save_settings_window_placement,
    sync_own_popup_backdrop_by_title, sync_own_popup_backdrop_by_title_force,
    sync_own_window_backdrop_by_title, sync_own_window_backdrop_by_title_force,
    DEFAULT_SETTINGS_HEIGHT_DIP, DEFAULT_SETTINGS_WIDTH_DIP,
    GpuiHostDiagnostics,
};

const TITLE_SETTINGS: &str = "Tools3000 设置中心";
const TITLE_SEARCH: &str = "Tools3000 搜索";
const TITLE_TODO: &str = TODO_WINDOW_TITLE;
const TITLE_KANBAN: &str = KANBAN_WINDOW_TITLE;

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

/// 搜索窗权威可见性状态机（#232 彻底封死极速连按 Alt+Space 3 处竞态）：
/// - `desired_visible`: 宿主权威逻辑可见态（不依赖尚未落地的异步 Win32 ShowWindow）；
/// - `toggle_epoch`: 单调递增版本号，每次显示/隐藏/关闭意图立即递增，所有在途异步复显与首帧揭幕回调
///   必须强校验 `epoch == current_epoch && desired_visible`，过期任务立即静默作废。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
struct SearchVisibilityGate {
    desired_visible: bool,
    toggle_epoch: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
enum SearchToggleDecision {
    Show { epoch: u64 },
    Hide { epoch: u64 },
}

impl SearchVisibilityGate {
    fn begin_show(&mut self) -> u64 {
        self.desired_visible = true;
        self.toggle_epoch = self.toggle_epoch.wrapping_add(1);
        self.toggle_epoch
    }

    fn mark_hidden(&mut self) -> u64 {
        self.desired_visible = false;
        self.toggle_epoch = self.toggle_epoch.wrapping_add(1);
        self.toggle_epoch
    }

    fn is_show_epoch_current(&self, epoch: u64) -> bool {
        self.desired_visible && self.toggle_epoch == epoch
    }

    /// 冷启建窗期间收到新搜索热键时的权威翻转裁决
    fn decide_while_opening(&mut self, is_toggle: bool, has_payload: bool) -> SearchToggleDecision {
        if is_toggle && !has_payload && self.desired_visible {
            SearchToggleDecision::Hide {
                epoch: self.mark_hidden(),
            }
        } else {
            SearchToggleDecision::Show {
                epoch: self.begin_show(),
            }
        }
    }

    /// 已建窗状态收到搜索热键时的权威裁决：
    /// - 以权威逻辑态为主，结合前台实况：
    ///   1. 逻辑态已要求显示且（尚未真正 ShowWindow 完成 || 正在当前桌面前台 || 处于刚呼出过渡期）-> 隐藏；
    ///   2. OS 明确证实窗口此刻正在当前桌面前台获焦 -> 隐藏；
    ///   3. 逻辑态为隐藏，或窗口虽可见但已被其他应用遮挡在后台 -> 显现并聚焦。
    fn decide_for_existing(
        &mut self,
        is_toggle: bool,
        has_payload: bool,
        fg_on_current_desktop: bool,
        visible_now: bool,
        view_recently_shown: bool,
    ) -> SearchToggleDecision {
        if is_toggle && !has_payload {
            let should_hide = (self.desired_visible
                && (!visible_now || fg_on_current_desktop || view_recently_shown))
                || fg_on_current_desktop;
            if should_hide {
                return SearchToggleDecision::Hide {
                    epoch: self.mark_hidden(),
                };
            }
        }
        SearchToggleDecision::Show {
            epoch: self.begin_show(),
        }
    }
}

fn is_bare_toggle_search_cmd(cmd: &HostUiCommand) -> bool {
    matches!(
        cmd,
        HostUiCommand::ShowSearch {
            initial_query: None,
            folder_scope: None,
            is_toggle: true,
        }
    )
}

/// 同帧管道 batch 折叠：当搜索窗当前未在前台显现时，将连续无参 `ShowSearch { is_toggle: true }`
/// 按奇偶精确抵消（偶数次完全抵消 0 复显/0 建窗，奇数次折叠为 1 次），彻底杜绝连发双复显。
fn coalesce_search_toggle_batch(
    batch: Vec<HostUiCommand>,
    search_currently_foreground_or_visible: bool,
) -> Vec<HostUiCommand> {
    if search_currently_foreground_or_visible || batch.len() < 2 {
        return batch;
    }
    let mut out: Vec<HostUiCommand> = Vec::with_capacity(batch.len());
    for cmd in batch {
        if is_bare_toggle_search_cmd(&cmd)
            && out.last().is_some_and(is_bare_toggle_search_cmd)
        {
            out.pop();
        } else {
            out.push(cmd);
        }
    }
    out
}

fn is_search_show_epoch_current(gate: &Arc<Mutex<SearchVisibilityGate>>, epoch: u64) -> bool {
    gate.lock()
        .map(|g| g.is_show_epoch_current(epoch))
        .unwrap_or(false)
}

#[derive(Default)]
struct OpenWindows {
    settings: Option<(AnyWindowHandle, Entity<SettingsAppView>)>,
    search: Option<(AnyWindowHandle, Entity<SearchAppView>)>,
    todo: Option<(AnyWindowHandle, Entity<TodoAppView>)>,
    kanban: Option<(AnyWindowHandle, Entity<KanbanAppView>)>,
    todo_quick_add: Option<(AnyWindowHandle, Entity<TodoQuickAddView>)>,
    reminder: Option<(AnyWindowHandle, Entity<TodoReminderView>)>,
    tray: Option<(AnyWindowHandle, Entity<TrayMenuView>)>,
    superpanel: Option<(AnyWindowHandle, Entity<SuperPanelView>)>,
    quicklook: Option<(AnyWindowHandle, Entity<QuickLookAppView>)>,
    translator: Option<(AnyWindowHandle, Entity<TranslatorAppView>)>,
    opening_settings: bool,
    opening_search: bool,
    search_desired_visible: bool,
    search_toggle_epoch: u64,
    search_gate: Arc<Mutex<SearchVisibilityGate>>,
    opening_todo: bool,
    opening_kanban: bool,
    opening_todo_quick_add: bool,
    opening_reminder: bool,
    opening_tray: bool,
    opening_superpanel: bool,
    opening_quicklook: bool,
    opening_translator: bool,
    // L1/L2 内存治理时间追踪（纯内存计时，零额外 OS 句柄）
    search_hidden_since: Option<Instant>,
    tray_hidden_since: Option<Instant>,
    superpanel_hidden_since: Option<Instant>,
    reminder_hidden_since: Option<Instant>,
    todo_quick_add_hidden_since: Option<Instant>,
    quicklook_hidden_since: Option<Instant>,
    translator_hidden_since: Option<Instant>,
    all_windows_gone_since: Option<Instant>,
    standby_trimmed_once: bool,
    pending_close_trim_at: Option<Instant>,
}

impl OpenWindows {
    fn sync_search_fields_from_gate(&mut self) {
        if let Ok(g) = self.search_gate.lock() {
            self.search_desired_visible = g.desired_visible;
            self.search_toggle_epoch = g.toggle_epoch;
        }
    }

    fn begin_search_show(&mut self) -> u64 {
        let epoch = self
            .search_gate
            .lock()
            .map(|mut g| g.begin_show())
            .unwrap_or_else(|_| {
                self.search_desired_visible = true;
                self.search_toggle_epoch = self.search_toggle_epoch.wrapping_add(1);
                self.search_toggle_epoch
            });
        self.search_desired_visible = true;
        self.search_toggle_epoch = epoch;
        epoch
    }

    fn mark_search_hidden(&mut self) -> u64 {
        let epoch = self
            .search_gate
            .lock()
            .map(|mut g| g.mark_hidden())
            .unwrap_or_else(|_| {
                self.search_desired_visible = false;
                self.search_toggle_epoch = self.search_toggle_epoch.wrapping_add(1);
                self.search_toggle_epoch
            });
        self.search_desired_visible = false;
        self.search_toggle_epoch = epoch;
        epoch
    }

    fn decide_search_while_opening(
        &mut self,
        is_toggle: bool,
        has_payload: bool,
    ) -> SearchToggleDecision {
        let decision = self
            .search_gate
            .lock()
            .map(|mut g| g.decide_while_opening(is_toggle, has_payload))
            .unwrap_or(SearchToggleDecision::Show {
                epoch: self.search_toggle_epoch.wrapping_add(1),
            });
        self.sync_search_fields_from_gate();
        decision
    }

    fn decide_search_for_existing(
        &mut self,
        is_toggle: bool,
        has_payload: bool,
        fg_on_current_desktop: bool,
        visible_now: bool,
        view_recently_shown: bool,
    ) -> SearchToggleDecision {
        let decision = self
            .search_gate
            .lock()
            .map(|mut g| {
                g.decide_for_existing(
                    is_toggle,
                    has_payload,
                    fg_on_current_desktop,
                    visible_now,
                    view_recently_shown,
                )
            })
            .unwrap_or(SearchToggleDecision::Show {
                epoch: self.search_toggle_epoch.wrapping_add(1),
            });
        self.sync_search_fields_from_gate();
        decision
    }

    fn clear_closed(&mut self, closed_id: WindowId) {
        let mut any_closed = false;
        if self.settings.as_ref().is_some_and(|(h, _)| h.window_id() == closed_id) {
            self.settings = None;
            any_closed = true;
        }
        if self.search.as_ref().is_some_and(|(h, _)| h.window_id() == closed_id) {
            self.search = None;
            self.search_hidden_since = None;
            let _ = self.mark_search_hidden();
            if crate::host_router::is_ipc_connected() {
                tools3000_ipc_client::call_rpc_fire_and_forget(
                    "quicklook",
                    "quicklook.syncSearchState",
                    serde_json::json!({ "visible": false, "hwnd": 0 }),
                );
            }
            any_closed = true;
        }
        if self.todo.as_ref().is_some_and(|(h, _)| h.window_id() == closed_id) {
            self.todo = None;
            any_closed = true;
        }
        if self.kanban.as_ref().is_some_and(|(h, _)| h.window_id() == closed_id) {
            self.kanban = None;
            any_closed = true;
        }
        if self.todo_quick_add.as_ref().is_some_and(|(h, _)| h.window_id() == closed_id) {
            self.todo_quick_add = None;
            self.todo_quick_add_hidden_since = None;
            any_closed = true;
        }
        if self.reminder.as_ref().is_some_and(|(h, _)| h.window_id() == closed_id) {
            self.reminder = None;
            self.reminder_hidden_since = None;
            any_closed = true;
        }
        if self.tray.as_ref().is_some_and(|(h, _)| h.window_id() == closed_id) {
            self.tray = None;
            self.tray_hidden_since = None;
            any_closed = true;
        }
        if self.superpanel.as_ref().is_some_and(|(h, _)| h.window_id() == closed_id) {
            self.superpanel = None;
            self.superpanel_hidden_since = None;
            if crate::host_router::is_ipc_connected() {
                tools3000_ipc_client::emit_event("superpanel", "hidden", serde_json::json!({}));
            }
            any_closed = true;
        }
        if self.quicklook.as_ref().is_some_and(|(h, _)| h.window_id() == closed_id) {
            self.quicklook = None;
            self.quicklook_hidden_since = None;
            if crate::host_router::is_ipc_connected() {
                tools3000_ipc_client::call_rpc_fire_and_forget(
                    "quicklook",
                    "quicklook.stateSync",
                    serde_json::json!({
                        "visible": false,
                        "pinned": false,
                        "mediaPlaying": false,
                        "hwnd": 0,
                        "path": ""
                    }),
                );
            }
            any_closed = true;
        }
        if self.translator.as_ref().is_some_and(|(h, _)| h.window_id() == closed_id) {
            self.translator = None;
            self.translator_hidden_since = None;
            any_closed = true;
        }
        if any_closed {
            // 关窗 850ms 后的冷路径触发一次温和工作集修剪（避开动画/输入热路径）
            self.pending_close_trim_at = Some(Instant::now() + Duration::from_millis(850));
        }
    }

    fn has_any_window_or_opening(&self) -> bool {
        self.settings.is_some()
            || self.search.is_some()
            || self.todo.is_some()
            || self.kanban.is_some()
            || self.todo_quick_add.is_some()
            || self.reminder.is_some()
            || self.tray.is_some()
            || self.superpanel.is_some()
            || self.quicklook.is_some()
            || self.translator.is_some()
            || self.opening_settings
            || self.opening_search
            || self.opening_todo
            || self.opening_kanban
            || self.opening_todo_quick_add
            || self.opening_reminder
            || self.opening_tray
            || self.opening_superpanel
            || self.opening_quicklook
            || self.opening_translator
    }

    fn mark_active(&mut self) {
        self.all_windows_gone_since = None;
        self.standby_trimmed_once = false;
    }
}

/// 安全销毁单个 GPUI 窗口（必须先从 OpenWindows 取出释放 RefMut 后调用，杜绝 on_window_closed 重入 BorrowMutError）
fn destroy_window_handle_safely(handle: AnyWindowHandle, cx: &mut App) {
    let _ = handle.update(cx, |_, window, _| {
        window.remove_window();
    });
}

/// 执行显式 L3 立即修剪：释放全部重视图缓存、销毁允许回收的隐藏窗口（严格尊重搜索常驻开关与 HDD 防抖），并收缩物理工作集
fn run_explicit_memory_trim(wins: &Rc<RefCell<OpenWindows>>, cfg: GpuiMemoryConfig, cx: &mut App) {
    let settings_slot = wins.borrow().settings.clone();
    if let Some((h, v)) = settings_slot {
        let _ = h.update(cx, |_, _, cx| {
            v.update(cx, |view, cx| view.release_transient_caches(cx));
        });
    }
    let search_slot = wins.borrow().search.clone();
    if let Some((h, v)) = search_slot {
        let _ = h.update(cx, |_, _, cx| {
            v.update(cx, |view, cx| view.release_transient_caches(cx));
        });
    }
    let quicklook_slot = wins.borrow().quicklook.clone();
    if let Some((h, v)) = quicklook_slot {
        let _ = h.update(cx, |_, _, cx| {
            v.update(cx, |view, cx| view.release_heavy_caches(cx));
        });
    }
    let translator_slot = wins.borrow().translator.clone();
    if let Some((h, v)) = translator_slot {
        let _ = h.update(cx, |_, _, cx| {
            v.update(cx, |view, cx| view.release_transient_caches(cx));
        });
    }

    let mut handles_to_destroy = Vec::new();
    {
        let mut g = wins.borrow_mut();
        if g.tray.is_some() && !is_own_window_visible(TRAY_WINDOW_TITLE) {
            if let Some((h, _)) = g.tray.take() {
                g.tray_hidden_since = None;
                handles_to_destroy.push(h);
            }
        }
        if g.superpanel.is_some() && !is_own_window_visible(SUPERPANEL_WINDOW_TITLE) {
            if let Some((h, _)) = g.superpanel.take() {
                g.superpanel_hidden_since = None;
                handles_to_destroy.push(h);
            }
        }
        if g.reminder.is_some() && !is_own_window_visible(REMINDER_WINDOW_TITLE) {
            if let Some((h, _)) = g.reminder.take() {
                g.reminder_hidden_since = None;
                handles_to_destroy.push(h);
            }
        }
        if g.todo_quick_add.is_some() && !is_own_window_visible(QUICK_ADD_WINDOW_TITLE) {
            if let Some((h, _)) = g.todo_quick_add.take() {
                g.todo_quick_add_hidden_since = None;
                handles_to_destroy.push(h);
            }
        }
        if !cfg.keep_search_resident && g.search.is_some() && !is_own_window_visible(TITLE_SEARCH) {
            if let Some((h, _)) = g.search.take() {
                g.search_hidden_since = None;
                let _ = g.mark_search_hidden();
                handles_to_destroy.push(h);
            }
        }
        if g.quicklook.is_some() && !is_own_window_visible(QUICKLOOK_WINDOW_TITLE) {
            if let Some((h, _)) = g.quicklook.take() {
                g.quicklook_hidden_since = None;
                handles_to_destroy.push(h);
            }
        }
        if g.translator.is_some() && !is_own_window_visible(TRANSLATOR_WINDOW_TITLE) {
            if let Some((h, _)) = g.translator.take() {
                g.translator_hidden_since = None;
                handles_to_destroy.push(h);
            }
        }
    }
    for h in handles_to_destroy {
        destroy_window_handle_safely(h, cx);
    }
    SettingsAppView::clear_all_settings_static_caches();
    let _ = trim_own_working_set(true, cfg.is_hdd);
}

/// 后台 5 秒周期巡检：执行 L1 隐藏浮窗 SwapChain 精准销毁 + L2 全窗归零自动退场 / 空壳热待命修剪
fn run_memory_governance_tick(
    wins: &Rc<RefCell<OpenWindows>>,
    cfg: GpuiMemoryConfig,
    ipc_managed: bool,
    cx: &mut App,
) -> bool {
    let now = Instant::now();
    let popup_delay = cfg.popup_idle_destroy_delay();
    let quicklook_delay = cfg.quicklook_idle_destroy_delay();
    let search_delay = cfg.search_idle_destroy_delay();
    let reminder_delay = Duration::from_secs(REMINDER_IDLE_DESTROY_SECS);

    // 探测设置窗是否持有外部交互租约（屏幕准星抓窗 / 全屏画手势 / 快捷键录制 / 二级模态窗 / 反馈提交中），
    // 有活跃租约时绝不意外触发退场或抢断工作集。
    let settings_has_lease = {
        let slot = wins.borrow().settings.clone();
        slot.is_some_and(|(_, v)| v.read(cx).has_active_external_lease())
    };

    let mut handles_to_destroy: Vec<AnyWindowHandle> = Vec::new();
    let mut should_soft_trim = false;
    let mut should_graceful_exit = false;

    {
        let mut g = wins.borrow_mut();

        // 1. 检测并回收已隐藏的托盘浮窗（释放 D3D11 SwapChain）
        if g.tray.is_some() {
            if is_own_window_visible(TRAY_WINDOW_TITLE) {
                g.tray_hidden_since = None;
            } else {
                let since = *g.tray_hidden_since.get_or_insert(now);
                if now.duration_since(since) >= popup_delay {
                    if let Some((h, _)) = g.tray.take() {
                        g.tray_hidden_since = None;
                        handles_to_destroy.push(h);
                    }
                }
            }
        }

        // 2. 检测并回收已隐藏的超级面板浮窗
        if g.superpanel.is_some() {
            if is_own_window_visible(SUPERPANEL_WINDOW_TITLE) {
                g.superpanel_hidden_since = None;
            } else {
                let since = *g.superpanel_hidden_since.get_or_insert(now);
                if now.duration_since(since) >= popup_delay {
                    if let Some((h, _)) = g.superpanel.take() {
                        g.superpanel_hidden_since = None;
                        handles_to_destroy.push(h);
                    }
                }
            }
        }

        // 3. 检测并回收已隐藏的待办提醒卡片浮窗
        if g.reminder.is_some() {
            if is_own_window_visible(REMINDER_WINDOW_TITLE) {
                g.reminder_hidden_since = None;
            } else {
                let since = *g.reminder_hidden_since.get_or_insert(now);
                if now.duration_since(since) >= reminder_delay {
                    if let Some((h, _)) = g.reminder.take() {
                        g.reminder_hidden_since = None;
                        handles_to_destroy.push(h);
                    }
                }
            }
        }

        // 3.1 检测并回收已隐藏的极速待办轻窗（关闭/闲置后彻底释放 SwapChain，不占后台内存）
        if g.todo_quick_add.is_some() {
            if is_own_window_visible(QUICK_ADD_WINDOW_TITLE) {
                g.todo_quick_add_hidden_since = None;
            } else {
                let since = *g.todo_quick_add_hidden_since.get_or_insert(now);
                if now.duration_since(since) >= popup_delay {
                    if let Some((h, _)) = g.todo_quick_add.take() {
                        g.todo_quick_add_hidden_since = None;
                        handles_to_destroy.push(h);
                    }
                }
            }
        }

        // 3.5 检测并回收已隐藏的 GPUI QuickLook 预览窗（SSD 45s / HDD 120s 保留连按空格 0ms 瞬开热态，超期彻底销毁 D3D11 SwapChain）
        if g.quicklook.is_some() {
            if is_own_window_visible(QUICKLOOK_WINDOW_TITLE) {
                g.quicklook_hidden_since = None;
            } else {
                let since = *g.quicklook_hidden_since.get_or_insert(now);
                if now.duration_since(since) >= quicklook_delay {
                    if let Some((h, _)) = g.quicklook.take() {
                        g.quicklook_hidden_since = None;
                        handles_to_destroy.push(h);
                    }
                }
            }
        }

        // 3.6 检测并回收已隐藏的独立翻译工作台（闲置后自动释放 D3D11 SwapChain，复用 QuickLook 同档 SSD/HDD 阈值）
        if g.translator.is_some() {
            if is_own_window_visible(TRANSLATOR_WINDOW_TITLE) {
                g.translator_hidden_since = None;
            } else {
                let since = *g.translator_hidden_since.get_or_insert(now);
                if now.duration_since(since) >= quicklook_delay {
                    if let Some((h, _)) = g.translator.take() {
                        g.translator_hidden_since = None;
                        handles_to_destroy.push(h);
                    }
                }
            }
        }

        // 4. 检测并回收已隐藏的全局秒搜窗口（严格遵守 /search/keepWindowResident 开关）
        if g.search.is_some() {
            if is_own_window_visible(TITLE_SEARCH) {
                g.search_hidden_since = None;
            } else {
                let since = *g.search_hidden_since.get_or_insert(now);
                if let Some(delay) = search_delay {
                    if now.duration_since(since) >= delay {
                        if let Some((h, _)) = g.search.take() {
                            g.search_hidden_since = None;
                            let _ = g.mark_search_hidden();
                            handles_to_destroy.push(h);
                        }
                    }
                }
            }
        }

        // 5. 关窗冷路径一次性软修剪
        if let Some(trim_at) = g.pending_close_trim_at {
            if now >= trim_at {
                g.pending_close_trim_at = None;
                should_soft_trim = true;
            }
        }

        // 6. L2 全窗归零治理（仅托管 IPC 模式且无外部交互租约时生效，绝不影响独立预览调试窗或抓窗/录手势任务）
        if ipc_managed && !settings_has_lease && !g.has_any_window_or_opening() && handles_to_destroy.is_empty() {
            let gone_since = *g.all_windows_gone_since.get_or_insert(now);
            match cfg.zero_window_exit_delay() {
                Some(exit_delay) => {
                    if now.duration_since(gone_since) >= exit_delay {
                        should_graceful_exit = true;
                    }
                }
                None => {
                    // WarmStandby 极速热待命：空壳达 5 秒后执行一次工作集软修剪，压至 ~12-18 MB
                    if !g.standby_trimmed_once && now.duration_since(gone_since) >= Duration::from_secs(5) {
                        g.standby_trimmed_once = true;
                        should_soft_trim = true;
                    }
                }
            }
        } else {
            g.all_windows_gone_since = None;
            g.standby_trimmed_once = false;
        }
    }

    if !handles_to_destroy.is_empty() {
        for h in handles_to_destroy {
            destroy_window_handle_safely(h, cx);
        }
        should_soft_trim = true;
    }

    if should_graceful_exit {
        announce_graceful_idle_exit();
        cx.quit();
        return true;
    }

    if should_soft_trim {
        let _ = trim_own_working_set(false, cfg.is_hdd);
    }

    false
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
            if window_shell::sync_color_profile_for_window_title(TITLE_SETTINGS) {
                let _ = handle.update(cx, |_, window, cx| {
                    apply_gpui_theme(live_dark, &live_accent, Some(window), cx);
                });
            }
            sync_own_window_backdrop_by_title(
                TITLE_SETTINGS,
                live_dark,
                current_surface_material(),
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
        let mut guard = wins.borrow_mut();
        guard.opening_settings = false;
        if let Ok(pair) = res {
            let handle = pair.0;
            guard.settings = Some(pair);
            drop(guard);

            // 隐藏态精准落位 + 强制重写 DWM 沉浸暗色与材质，杜绝：
            //   1. 先居中闪现再拽回记忆坐标的“跳一下”；
            //   2. 新/复用 HWND 未写入 DWMWA_USE_IMMERSIVE_DARK_MODE 导致的深色亚克力灰白惨雾！
            let (_restored, want_max) =
                restore_settings_window_placement_and_check_maximized(TITLE_SETTINGS);
            if window_shell::sync_color_profile_for_window_title(TITLE_SETTINGS) {
                let _ = cx.update(|cx| {
                    let _ = handle.update(cx, |_, window, cx| {
                        apply_gpui_theme(live_dark, &accent_after, Some(window), cx);
                    });
                });
            }
            let mat_now = current_surface_material();
            sync_own_window_backdrop_by_title_force(TITLE_SETTINGS, live_dark, mat_now);

            // 等待 GPUI 首帧 GPU 渲染提交后再原地一次性显现（加 140ms 兜底防隐藏不触发 VSync）
            let revealed_once = Arc::new(AtomicBool::new(false));
            let reveal_on_frame_once = revealed_once.clone();
            let _ = cx.update(|cx| {
                let _ = handle.update(cx, |_, window, _cx| {
                    window.refresh();
                    window.on_next_frame(move |_window, cx| {
                        if reveal_on_frame_once.swap(true, Ordering::AcqRel) {
                            return;
                        }
                        cx.spawn(async move |_cx| {
                            let eff_dark = current_effective_dark_mode(live_dark);
                            let eff_mat = current_surface_material();
                            sync_own_window_backdrop_by_title_force(
                                TITLE_SETTINGS,
                                eff_dark,
                                eff_mat,
                            );
                            reveal_and_focus_own_window_with_maximize(TITLE_SETTINGS, want_max);
                            sync_own_window_backdrop_by_title_force(
                                TITLE_SETTINGS,
                                eff_dark,
                                eff_mat,
                            );
                        })
                        .detach();
                    });
                });
            });

            cx.background_executor()
                .timer(Duration::from_millis(140))
                .await;
            if revealed_once.swap(true, Ordering::AcqRel) {
                return;
            }
            let eff_dark = current_effective_dark_mode(live_dark);
            let eff_mat = current_surface_material();
            sync_own_window_backdrop_by_title_force(TITLE_SETTINGS, eff_dark, eff_mat);
            reveal_and_focus_own_window_with_maximize(TITLE_SETTINGS, want_max);
            sync_own_window_backdrop_by_title_force(TITLE_SETTINGS, eff_dark, eff_mat);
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
                        let _ = cx.update(|cx| {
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
            // 读取建窗完成瞬间的权威逻辑态与最新 epoch（完美支持冷启期间 1/2/3 次连续翻转：
            // 偶数次 -> desired_visible=false 立即静默隐藏；奇数次 -> 以最新 reveal_epoch 进入首帧揭幕校验）
            let (want_visible_now, reveal_epoch) = gate_for_task
                .lock()
                .map(|g| (g.desired_visible, g.toggle_epoch))
                .unwrap_or((false, req_epoch));
            if !want_visible_now {
                let _ = cx.update(|cx| {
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
            let _ = cx.update(|cx| {
                let _ = handle.update(cx, |_, window, _cx| {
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
                            let _ = cx.update(|cx| {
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
            let _ = cx.update(|cx| {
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
                if !preview_only {
                    window.activate_window();
                }
            })
            .is_ok()
        {
            let h_async = handle;
            cx.spawn(async move |cx| {
                if !preview_only || !already_visible {
                    reveal_and_focus_own_window(QUICKLOOK_WINDOW_TITLE);
                }
                if window_shell::sync_color_profile_for_window_title(QUICKLOOK_WINDOW_TITLE) {
                    let _ = cx.update(|cx| {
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
            reveal_and_focus_own_window(QUICKLOOK_WINDOW_TITLE);
            if window_shell::sync_color_profile_for_window_title(QUICKLOOK_WINDOW_TITLE) {
                let _ = cx.update(|cx| {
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
        if is_toggle && !has_text && is_own_window_visible(TRANSLATOR_WINDOW_TITLE) {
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
                window.activate_window();
            })
            .is_ok();
        if ok {
            reveal_and_focus_own_window(TRANSLATOR_WINDOW_TITLE);
            if window_shell::sync_color_profile_for_window_title(TRANSLATOR_WINDOW_TITLE) {
                let _ = handle.update(cx, |_, window, cx| {
                    apply_gpui_theme(dark, &accent_sync, Some(window), cx);
                });
            }
            sync_own_window_backdrop_by_title_force(
                TRANSLATOR_WINDOW_TITLE,
                current_effective_dark_mode(dark),
                current_surface_material(),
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
    let opts = build_app_window_options(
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
        window.on_window_should_close(cx, move |_window, _cx| {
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
        let mut guard = wins.borrow_mut();
        guard.opening_translator = false;
        if let Ok(pair) = res {
            let handle = pair.0;
            guard.translator = Some(pair);
            drop(guard);
            reveal_and_focus_own_window(TRANSLATOR_WINDOW_TITLE);
            if window_shell::sync_color_profile_for_window_title(TRANSLATOR_WINDOW_TITLE) {
                let _ = cx.update(|cx| {
                    let _ = handle.update(cx, |_, window, cx| {
                        apply_gpui_theme(dark, &accent_after, Some(window), cx);
                    });
                });
            }
            sync_own_window_backdrop_by_title_force(
                TRANSLATOR_WINDOW_TITLE,
                current_effective_dark_mode(dark),
                current_surface_material(),
            );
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
    let has_target_task = task_id.as_deref().is_some_and(|s| !s.trim().is_empty());
    let existing = wins.borrow().todo.clone();
    if let Some((handle, view)) = existing {
        let target_view = view_name.clone();
        let target_task = task_id.clone();
        if handle
            .update(cx, |_, window, cx| {
                view.update(cx, |v, cx| v.switch_view(target_view, target_task, window, cx));
                window.activate_window();
            })
            .is_ok()
        {
            reveal_and_focus_own_window(TITLE_TODO);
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
    let live_dark = current_effective_dark_mode(dark);
    let live_accent = current_effective_accent_id(&accent);
    let opts = build_app_window_options(TITLE_TODO, 1120.0, 720.0, 330.0, 420.0, cx);
    let task = gpui_kit::open_window(opts, cx, move |window, cx| {
        window.on_window_should_close(cx, move |_window, _cx| {
            cleanup_own_window_backdrop_cache_by_title(TITLE_TODO);
            true
        });
        apply_gpui_theme(live_dark, &live_accent, Some(window), cx);
        cx.new(|cx| {
            let mut v = TodoAppView::new(view_name, task_id, live_dark, live_accent, window, cx);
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
            reveal_and_focus_own_window(TITLE_TODO);
            sync_own_window_backdrop_by_title_force(
                TITLE_TODO,
                current_effective_dark_mode(dark),
                current_surface_material(),
            );
            if should_auto_focus_add {
                let _ = cx.update(|cx| {
                    let _ = handle.update(cx, |_, window, cx| {
                        view.update(cx, |v, cx| v.focus_quick_add(window, cx));
                    });
                });
            }
        }
    })
    .detach();
}

fn open_or_focus_kanban(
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
            reveal_and_focus_own_window(TITLE_KANBAN);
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
    // 独立宽屏看板工作台窗口（默认 1240x760，最小 720x500，与待办清单互不干扰）
    let opts = build_app_window_options(TITLE_KANBAN, 1240.0, 760.0, 720.0, 500.0, cx);
    let task = gpui_kit::open_window(opts, cx, move |window, cx| {
        window.on_window_should_close(cx, move |_window, _cx| {
            cleanup_own_window_backdrop_cache_by_title(TITLE_KANBAN);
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
            reveal_and_focus_own_window(TITLE_KANBAN);
            sync_own_window_backdrop_by_title_force(
                TITLE_KANBAN,
                current_effective_dark_mode(dark),
                current_surface_material(),
            );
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
            let _ = sync_own_popup_backdrop_by_title(QUICK_ADD_WINDOW_TITLE, live_dark, cur_mat);
            let _ = place_and_focus_quick_add_centered(QUICK_ADD_WIDTH_DIP, QUICK_ADD_HEIGHT_DIP);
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
            let _ = cx.update(|cx| {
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
        let cur_mat = current_surface_material();
        let accent_for_sync = accent.clone();
        let mut target_h = TRAY_HEIGHT_DIP;
        let ok = handle
            .update(cx, |_, _window, cx| {
                view.update(cx, |v, cx| {
                    v.sync_appearance_from_host(dark, accent_for_sync, cur_mat, cx);
                    v.on_shown(invoker, cx);
                    target_h = v.desired_height_dip();
                });
            })
            .is_ok();
        if ok {
            let _ = sync_own_popup_backdrop_by_title(
                TRAY_WINDOW_TITLE,
                dark,
                current_surface_material(),
            );
            // 先在隐藏态精确落位到新锚点坐标，再一次性显窗获焦，杜绝跨屏/任务栏换位复弹时在旧坐标闪现 1 帧
            // 且不再调用 window.activate_window()，防止 GPUI 异步 SetWindowPlacement 覆写位置/尺寸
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
    let live_dark = current_effective_dark_mode(dark);
    let live_accent = current_effective_accent_id(&accent);
    let task = gpui_kit::open_window(opts, cx, move |window, cx| {
        window.on_window_should_close(cx, move |_window, _cx| {
            cleanup_own_window_backdrop_cache_by_title(TRAY_WINDOW_TITLE);
            true
        });
        apply_gpui_theme(live_dark, &live_accent, Some(window), cx);
        cx.new(|cx| TrayMenuView::new(live_dark, live_accent, invoker, window, cx))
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
    let (mon_wl, mon_wt, mon_wr, mon_wb, mon_scale) =
        cursor_or_point_monitor_work_and_scale(anchor_x, anchor_y);
    let existing = wins.borrow().superpanel.clone();
    if let Some((handle, view)) = existing {
        let p_clone = payload.clone();
        let ok = handle
            .update(cx, |_, window, cx| {
                view.update(cx, |v, cx| v.update_payload(p_clone, window, cx));
            })
            .is_ok();
        if ok {
            let _ = sync_own_popup_backdrop_by_title(
                SUPERPANEL_WINDOW_TITLE,
                dark,
                current_surface_material(),
            );
            // 先隐藏态落位再激活，杜绝跨屏复弹在旧坐标闪 1 帧；
            // 不调用 window.activate_window()，防止 GPUI 异步消费 initial_placement 把窗口覆写回巨型默认矩形或模拟假 Alt
            let _ = place_and_focus_popup_window(
                SUPERPANEL_WINDOW_TITLE,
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
    let live_dark = current_effective_dark_mode(dark);
    let live_accent = current_effective_accent_id(&accent);
    let task = gpui_kit::open_window(opts, cx, move |window, cx| {
        window.on_window_should_close(cx, move |_window, _cx| {
            cleanup_own_window_backdrop_cache_by_title(SUPERPANEL_WINDOW_TITLE);
            true
        });
        apply_gpui_theme(live_dark, &live_accent, Some(window), cx);
        cx.new(|cx| SuperPanelView::new(payload, live_dark, live_accent, window, cx))
    });
    cx.spawn(async move |_| {
        let res = task.await;
        let mut guard = wins.borrow_mut();
        guard.opening_superpanel = false;
        if let Ok(pair) = res {
            guard.superpanel = Some(pair);
            drop(guard);
            let _ = sync_own_popup_backdrop_by_title_force(
                SUPERPANEL_WINDOW_TITLE,
                current_effective_dark_mode(live_dark),
                current_surface_material(),
            );
            let (live_wl, live_wt, live_wr, live_wb, live_scale) =
                cursor_or_point_monitor_work_and_scale(anchor_x, anchor_y);
            let _ = place_and_focus_popup_window(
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
        }
    })
    .detach();
}

fn hide_superpanel_window() {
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
    };
    let mut store =
        tools3000_todo_engine::TodoStore::open(tools3000_todo_engine::TodoStore::default_data_dir())?;
    let _ = store.add_task(params)?;
    Ok(())
}

fn main() {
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
    if let Some(lang_flag) = parse_flag_value("--lang") {
        let _ = crate::i18n::set_locale_state(&lang_flag, None, None, None, None);
    }

    gpui_kit::application()
        .with_assets(Tools3000Assets)
        .run(move |cx| {
            gpui_kit::init(cx);
            // 依赖倒置：注入全窗口 DWM 材质同步回调，保持 color_management <- theme_bridge <- window_shell 单向 DAG
            theme_bridge::register_backdrop_sync_hook(window_shell::sync_all_app_windows_backdrop);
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
                        let _ = cx.update(|cx| register_bundled_font_bytes(cx, bytes));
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
                    let is_settings = wins_closed
                        .borrow()
                        .settings
                        .as_ref()
                        .map(|(h, _)| h.window_id() == closed_id)
                        .unwrap_or(false);
                    if is_settings {
                        save_settings_window_placement(TITLE_SETTINGS);
                        // 设置窗关闭立即回收进程级缩略图与工作区图标解码缓存，防止关窗后静态位图滞留堆内存
                        SettingsAppView::clear_all_settings_static_caches();
                    }
                    wins_closed.borrow_mut().clear_closed(closed_id);
                })
                .detach();
            }
            let open_mode = standalone
                .clone()
                .unwrap_or_else(|| if ipc_ok { "ipc".into() } else { "settings".into() });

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
                "kanban" => {
                    open_or_focus_kanban(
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
                                w.borrow_mut().mark_active();
                                let a = cur_accent.clone();
                                let dk = cur_dark;
                                let _ = cx.update(|cx| {
                                    open_or_focus_search(w, initial_query, folder_scope, is_toggle, dk, a, cx);
                                });
                            }
                            HostUiCommand::ShowTodo { view, task_id } => {
                                let w = wins.clone();
                                w.borrow_mut().mark_active();
                                let a = cur_accent.clone();
                                let dk = cur_dark;
                                let _ = cx.update(|cx| {
                                    open_or_focus_todo(w, view, task_id, dk, a, cx);
                                });
                            }
                            HostUiCommand::ShowKanban { board_id, task_id } => {
                                let w = wins.clone();
                                w.borrow_mut().mark_active();
                                let a = cur_accent.clone();
                                let dk = cur_dark;
                                let _ = cx.update(|cx| {
                                    open_or_focus_kanban(w, board_id, task_id, dk, a, cx);
                                });
                            }
                            HostUiCommand::ShowTodoQuickAdd { view } => {
                                let w = wins.clone();
                                w.borrow_mut().mark_active();
                                let a = cur_accent.clone();
                                let dk = cur_dark;
                                let _ = cx.update(|cx| {
                                    open_or_focus_todo_quick_add(w, view, dk, a, cx);
                                });
                            }
                            HostUiCommand::ShowTodoReminder { payload } => {
                                let w = wins.clone();
                                w.borrow_mut().mark_active();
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
                                    let kanban_slot = w.borrow().kanban.clone();
                                    if let Some((h, v)) = todo_slot {
                                        let _ = h.update(cx, |_, _, cx| {
                                            v.update(cx, |view, cx| view.reload_store(cx));
                                        });
                                    }
                                    if let Some((h, v)) = kanban_slot {
                                        let _ = h.update(cx, |_, _, cx| {
                                            v.update(cx, |view, cx| view.reload_store(cx));
                                        });
                                    }
                                });
                            }
                            HostUiCommand::QuickAddTodo { payload } => {
                                if execute_quick_add_todo_json(&payload).is_ok() {
                                    let w = wins.clone();
                                    let _ = cx.update(|cx| {
                                        let todo_slot = w.borrow().todo.clone();
                                        let kanban_slot = w.borrow().kanban.clone();
                                        if let Some((h, v)) = todo_slot {
                                            let _ = h.update(cx, |_, _, cx| {
                                                v.update(cx, |view, cx| view.reload_store(cx));
                                            });
                                        }
                                        if let Some((h, v)) = kanban_slot {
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
                                w.borrow_mut().mark_active();
                                let a = cur_accent.clone();
                                let dk = cur_dark;
                                let _ = cx.update(|cx| {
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
                                let _ = cx.update(|cx| {
                                    open_or_focus_quicklook(w, path, preview_only, dk, a, cx);
                                });
                            }
                            HostUiCommand::HideQuickLook => {
                                let w = wins.clone();
                                let _ = cx.update(|cx| {
                                    hide_quicklook_window(w, cx);
                                });
                            }
                            HostUiCommand::StepQuickLookSibling { delta } => {
                                let w = wins.clone();
                                let _ = cx.update(|cx| {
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
                                let _ = cx.update(|cx| {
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
                                let _ = cx.update(|cx| {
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
                                let _ = cx.update(|cx| {
                                    hide_translator_window(w, cx);
                                });
                            }
                            HostUiCommand::HostEvent { event, payload } => {
                                let w = wins.clone();
                                let _ = cx.update(|cx| {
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
                                                if found {
                                                    if let Some(ui_obj) = resp.get("ui").and_then(Value::as_object) {
                                                        for (k, v) in ui_obj {
                                                            if let Some(s) = v.as_str() {
                                                                map.insert(k.clone(), s.to_string());
                                                            }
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
                                let _ = cx.update(|cx| {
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
                                    let kanban_slot = w.borrow().kanban.clone();
                                    let todo_qa_slot = w.borrow().todo_quick_add.clone();
                                    let reminder_slot = w.borrow().reminder.clone();
                                    let tray_slot = w.borrow().tray.clone();
                                    let super_slot = w.borrow().superpanel.clone();
                                    let ql_slot = w.borrow().quicklook.clone();
                                    let translator_slot = w.borrow().translator.clone();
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
                                    if let Some((h, v)) = kanban_slot {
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
                                });
                            }
                            HostUiCommand::RefreshLocale => {
                                let w = wins.clone();
                                let _ = cx.update(|cx| {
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
                                    if let Some((h, v)) = slots.kanban.clone() {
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
                            }
                            HostUiCommand::TrimMemory => {
                                let w = wins.clone();
                                let cfg_snap = *mem_loop.borrow();
                                let _ = cx.update(|cx| {
                                    run_explicit_memory_trim(&w, cfg_snap, cx);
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

#[cfg(test)]
mod tests {
    use super::*;

    fn bare_toggle_cmd() -> HostUiCommand {
        HostUiCommand::ShowSearch {
            initial_query: None,
            folder_scope: None,
            is_toggle: true,
        }
    }

    #[test]
    fn search_visibility_gate_prevents_stale_async_reveal_after_rapid_double_toggle() {
        let mut gate = SearchVisibilityGate::default();
        assert!(!gate.desired_visible);
        assert_eq!(gate.toggle_epoch, 0);

        // 1. 隐藏态首次按 Alt+Space -> 期望显现，获取 epoch = 1
        let d1 = gate.decide_for_existing(true, false, false, false, false);
        assert_eq!(d1, SearchToggleDecision::Show { epoch: 1 });
        assert!(gate.is_show_epoch_current(1));

        // 2. 异步复显尚未落地 (visible_now = false) 时极速连按第二次 Alt+Space -> 权威逻辑态直接翻转隐藏
        let d2 = gate.decide_for_existing(true, false, false, false, false);
        assert_eq!(d2, SearchToggleDecision::Hide { epoch: 2 });
        assert!(!gate.desired_visible);
        // 第 1 次在途异步复显闭包校验 epoch = 1 立即失效作废
        assert!(!gate.is_show_epoch_current(1));

        // 3. 再次按 Alt+Space -> 正常重新显现 (epoch = 3)
        let d3 = gate.decide_for_existing(true, false, false, false, false);
        assert_eq!(d3, SearchToggleDecision::Show { epoch: 3 });
        assert!(gate.is_show_epoch_current(3));

        // 4. 失焦/ESC/叉号触发隐藏同步 -> desired_visible 复位且 epoch 递增，旧任务立刻作废
        let e4 = gate.mark_hidden();
        assert_eq!(e4, 4);
        assert!(!gate.desired_visible);
        assert!(!gate.is_show_epoch_current(3));
    }

    #[test]
    fn search_visibility_gate_handles_opening_toggles_and_background_refocus() {
        let mut gate = SearchVisibilityGate::default();
        // 冷启建窗中连续翻转：开 -> 关 -> 开
        let open_epoch = gate.begin_show();
        assert_eq!(open_epoch, 1);
        assert_eq!(
            gate.decide_while_opening(true, false),
            SearchToggleDecision::Hide { epoch: 2 }
        );
        assert!(!gate.is_show_epoch_current(open_epoch));
        assert_eq!(
            gate.decide_while_opening(true, false),
            SearchToggleDecision::Show { epoch: 3 }
        );
        assert!(gate.is_show_epoch_current(3));

        // 窗口固定可见但被其他软件遮挡在后台 (visible=true, fg=false, recently_shown=false)：
        // 按 Alt+Space 必须裁决为 Show 重新拉回前台而非误隐藏
        assert_eq!(
            gate.decide_for_existing(true, false, false, true, false),
            SearchToggleDecision::Show { epoch: 4 }
        );

        // 窗口在前台获焦时按 Alt+Space -> 裁决为 Hide
        assert_eq!(
            gate.decide_for_existing(true, false, true, true, false),
            SearchToggleDecision::Hide { epoch: 5 }
        );

        // 带显式查询参数时始终 Show，绝不误隐藏
        let _ = gate.begin_show();
        assert!(matches!(
            gate.decide_for_existing(true, true, true, true, true),
            SearchToggleDecision::Show { .. }
        ));
    }

    #[test]
    fn coalesce_search_toggle_batch_cancels_even_pairs_and_preserves_odd_and_payloads() {
        // 隐藏态同帧连续 2 条无参 toggle -> 完全抵消为空
        let pair = coalesce_search_toggle_batch(vec![bare_toggle_cmd(), bare_toggle_cmd()], false);
        assert!(pair.is_empty());

        // 隐藏态同帧连续 3 条无参 toggle -> 折叠为 1 条
        let triple = coalesce_search_toggle_batch(
            vec![bare_toggle_cmd(), bare_toggle_cmd(), bare_toggle_cmd()],
            false,
        );
        assert_eq!(triple.len(), 1);

        // 带 query 的 ShowSearch 绝不被抵消
        let with_query = coalesce_search_toggle_batch(
            vec![
                HostUiCommand::ShowSearch {
                    initial_query: Some("cargo".into()),
                    folder_scope: None,
                    is_toggle: true,
                },
                bare_toggle_cmd(),
            ],
            false,
        );
        assert_eq!(with_query.len(), 2);

        // 前台可见态不提前抵消（交给状态机结合 QuickLook 预览语义裁决）
        let fg_pair =
            coalesce_search_toggle_batch(vec![bare_toggle_cmd(), bare_toggle_cmd()], true);
        assert_eq!(fg_pair.len(), 2);
    }
}
