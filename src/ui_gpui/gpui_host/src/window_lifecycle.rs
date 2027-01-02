// ─────────────────────────────────────────────────────────────────────────────
// window_lifecycle.rs — 多窗宿主实例表、搜索显隐状态机与 L1/L2/L3 内存治理循环
// ─────────────────────────────────────────────────────────────────────────────

#![allow(unused_imports)]

use std::cell::RefCell;
use std::rc::Rc;
use std::sync::{Arc, Mutex};
use std::time::{Duration, Instant};

use gpui_kit::{AnyWindowHandle, App, Entity, WindowId};
use serde_json::Value;

use crate::host_router::HostUiCommand;
use crate::memory_governor::{
    announce_graceful_idle_exit, trim_own_working_set, GpuiMemoryConfig,
    REMINDER_IDLE_DESTROY_SECS,
};
use crate::power_monitor;
use crate::views;
use crate::views::quicklook::{QuickLookAppView, QUICKLOOK_WINDOW_TITLE};
use crate::views::search_view::SearchAppView;
use crate::views::settings_view::SettingsAppView;
use crate::views::superpanel_view::{SuperPanelView, SUPERPANEL_WINDOW_TITLE};
use crate::views::todo::quick_add::{TodoQuickAddView, QUICK_ADD_WINDOW_TITLE};
use crate::views::todo::reminder_popup::{TodoReminderView, REMINDER_WINDOW_TITLE};
use crate::views::todo::{TodoAppView, TODO_WINDOW_TITLE};
use crate::views::translator_view::{TranslatorAppView, TRANSLATOR_WINDOW_TITLE};
use crate::views::tray_view::{TrayMenuView, TRAY_WINDOW_TITLE};
use crate::window_shell::is_own_window_visible;
use crate::{TITLE_SEARCH, TITLE_SETTINGS};

/// 搜索窗权威可见性状态机（#232 彻底封死极速连按 Alt+Space 3 处竞态）：
/// - `desired_visible`: 宿主权威逻辑可见态（不依赖尚未落地的异步 Win32 ShowWindow）；
/// - `toggle_epoch`: 单调递增版本号，每次显示/隐藏/关闭意图立即递增，所有在途异步复显与首帧揭幕回调
///   必须强校验 `epoch == current_epoch && desired_visible`，过期任务立即静默作废。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(crate) struct SearchVisibilityGate {
    pub(crate) desired_visible: bool,
    pub(crate) toggle_epoch: u64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(crate) enum SearchToggleDecision {
    Show { epoch: u64 },
    Hide { epoch: u64 },
}

impl SearchVisibilityGate {
    pub(crate) fn begin_show(&mut self) -> u64 {
        self.desired_visible = true;
        self.toggle_epoch = self.toggle_epoch.wrapping_add(1);
        self.toggle_epoch
    }

    pub(crate) fn mark_hidden(&mut self) -> u64 {
        self.desired_visible = false;
        self.toggle_epoch = self.toggle_epoch.wrapping_add(1);
        self.toggle_epoch
    }

    pub(crate) fn is_show_epoch_current(&self, epoch: u64) -> bool {
        self.desired_visible && self.toggle_epoch == epoch
    }

    /// 冷启建窗期间收到新搜索热键时的权威翻转裁决
    pub(crate) fn decide_while_opening(&mut self, is_toggle: bool, has_payload: bool) -> SearchToggleDecision {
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
    pub(crate) fn decide_for_existing(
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

pub(crate) fn is_bare_toggle_search_cmd(cmd: &HostUiCommand) -> bool {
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
pub(crate) fn coalesce_search_toggle_batch(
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

pub(crate) fn is_search_show_epoch_current(gate: &Arc<Mutex<SearchVisibilityGate>>, epoch: u64) -> bool {
    gate.lock()
        .map(|g| g.is_show_epoch_current(epoch))
        .unwrap_or(false)
}

#[derive(Default)]
pub(crate) struct OpenWindows {
    pub(crate) settings: Option<(AnyWindowHandle, Entity<SettingsAppView>)>,
    pub(crate) search: Option<(AnyWindowHandle, Entity<SearchAppView>)>,
    pub(crate) todo: Option<(AnyWindowHandle, Entity<TodoAppView>)>,
    pub(crate) todo_quick_add: Option<(AnyWindowHandle, Entity<TodoQuickAddView>)>,
    pub(crate) reminder: Option<(AnyWindowHandle, Entity<TodoReminderView>)>,
    pub(crate) tray: Option<(AnyWindowHandle, Entity<TrayMenuView>)>,
    pub(crate) superpanel: Option<(AnyWindowHandle, Entity<SuperPanelView>)>,
    pub(crate) quicklook: Option<(AnyWindowHandle, Entity<QuickLookAppView>)>,
    pub(crate) translator: Option<(AnyWindowHandle, Entity<TranslatorAppView>)>,
    pub(crate) clipboard_state: Rc<RefCell<views::clipboard::role_host::ClipboardRoleState>>,
    pub(crate) pending_workflow_approval: Option<Value>,
    pub(crate) opening_settings: bool,
    pub(crate) opening_search: bool,
    pub(crate) search_desired_visible: bool,
    pub(crate) search_toggle_epoch: u64,
    pub(crate) search_gate: Arc<Mutex<SearchVisibilityGate>>,
    pub(crate) opening_todo: bool,
    pub(crate) opening_todo_quick_add: bool,
    pub(crate) opening_reminder: bool,
    pub(crate) opening_tray: bool,
    pub(crate) opening_superpanel: bool,
    pub(crate) opening_quicklook: bool,
    pub(crate) opening_translator: bool,
    // L1/L2 内存治理时间追踪（纯内存计时，零额外 OS 句柄）
    pub(crate) settings_hidden_since: Option<Instant>,
    pub(crate) search_hidden_since: Option<Instant>,
    pub(crate) tray_hidden_since: Option<Instant>,
    pub(crate) superpanel_hidden_since: Option<Instant>,
    pub(crate) reminder_hidden_since: Option<Instant>,
    pub(crate) todo_quick_add_hidden_since: Option<Instant>,
    pub(crate) quicklook_hidden_since: Option<Instant>,
    pub(crate) translator_hidden_since: Option<Instant>,
    pub(crate) clipboard_hidden_since: Option<Instant>,
    pub(crate) all_windows_gone_since: Option<Instant>,
    pub(crate) standby_trimmed_once: bool,
    pub(crate) pending_close_trim_at: Option<Instant>,
}

impl OpenWindows {
    pub(crate) fn sync_search_fields_from_gate(&mut self) {
        if let Ok(g) = self.search_gate.lock() {
            self.search_desired_visible = g.desired_visible;
            self.search_toggle_epoch = g.toggle_epoch;
        }
    }

    pub(crate) fn begin_search_show(&mut self) -> u64 {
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

    pub(crate) fn mark_search_hidden(&mut self) -> u64 {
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

    pub(crate) fn decide_search_while_opening(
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

    pub(crate) fn decide_search_for_existing(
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

    pub(crate) fn clear_closed(&mut self, closed_id: WindowId) {
        let mut any_closed = false;
        if self.settings.as_ref().is_some_and(|(h, _)| h.window_id() == closed_id) {
            self.settings = None;
            self.settings_hidden_since = None;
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
        {
            let mut cst = self.clipboard_state.borrow_mut();
            if cst
                .window
                .as_ref()
                .is_some_and(|(h, _)| h.window_id() == closed_id)
            {
                cst.window = None;
                self.clipboard_hidden_since = None;
                views::clipboard::win32_bridge::set_active_hwnd(0);
                views::clipboard::win32_bridge::cleanup_thread_local_sinks();
                any_closed = true;
            }
        }
        if any_closed {
            // 关窗 850ms 后的冷路径触发一次温和工作集修剪（避开动画/输入热路径）
            self.pending_close_trim_at = Some(Instant::now() + Duration::from_millis(850));
        }
    }

    pub(crate) fn has_any_window_or_opening(&self) -> bool {
        self.settings.is_some()
            || self.search.is_some()
            || self.todo.is_some()
            || self.todo_quick_add.is_some()
            || self.reminder.is_some()
            || self.tray.is_some()
            || self.superpanel.is_some()
            || self.quicklook.is_some()
            || self.translator.is_some()
            || self.clipboard_state.borrow().window.is_some()
            || self.clipboard_state.borrow().opening
            || self.opening_settings
            || self.opening_search
            || self.opening_todo
            || self.opening_todo_quick_add
            || self.opening_reminder
            || self.opening_tray
            || self.opening_superpanel
            || self.opening_quicklook
            || self.opening_translator
    }

    pub(crate) fn mark_active(&mut self) {
        self.all_windows_gone_since = None;
        self.standby_trimmed_once = false;
    }
}

/// 安全销毁单个 GPUI 窗口（必须先从 OpenWindows 取出释放 RefMut 后调用，杜绝 on_window_closed 重入 BorrowMutError）
pub(crate) fn destroy_window_handle_safely(handle: AnyWindowHandle, cx: &mut App) {
    let _ = handle.update(cx, |_, window, _| {
        window.remove_window();
    });
}

/// 判断指定窗口在 L1/L3 治理期间是否应保活（支持外部租约或息屏前原本可见被暂停合成的保护）
#[inline]
pub(crate) fn should_keep_window_alive_on_trim(title: &str, extra_keep_alive: bool) -> bool {
    extra_keep_alive || power_monitor::is_title_suspended_for_display_off(title)
}

/// 纯泛型 L1 显式清理核心逻辑：若槽位存在、未受保活且当前不可见，则取出句柄并清零隐藏计时器
pub(crate) fn take_slot_if_hidden<T>(
    slot: &mut Option<T>,
    hidden_since: &mut Option<Instant>,
    keep_alive: bool,
    is_visible: bool,
) -> Option<T> {
    if slot.is_some() {
        if keep_alive || is_visible {
            *hidden_since = None;
        } else if let Some(h) = slot.take() {
            *hidden_since = None;
            return Some(h);
        }
    }
    None
}

/// 纯泛型 L1 闲置回收核心逻辑：可见或受保活时清零计时，隐藏达到阈值后取出销毁
pub(crate) fn reap_slot_if_idle_hidden<T>(
    slot: &mut Option<T>,
    hidden_since: &mut Option<Instant>,
    keep_alive: bool,
    is_visible: bool,
    now: Instant,
    delay: Duration,
) -> Option<T> {
    if slot.is_some() {
        if keep_alive || is_visible {
            *hidden_since = None;
        } else {
            let since = *hidden_since.get_or_insert(now);
            if now.duration_since(since) >= delay
                && let Some(h) = slot.take()
            {
                *hidden_since = None;
                return Some(h);
            }
        }
    }
    None
}

/// 通用 L1 显式清理助手：若窗口处于隐藏态且未受保活则取出句柄供释放并清零计时器
pub(crate) fn take_if_hidden<V>(
    slot: &mut Option<(AnyWindowHandle, Entity<V>)>,
    hidden_since: &mut Option<Instant>,
    title: &str,
    keep_alive: bool,
    out: &mut Vec<AnyWindowHandle>,
) {
    if let Some((h, _)) =
        take_slot_if_hidden(slot, hidden_since, keep_alive, is_own_window_visible(title))
    {
        out.push(h);
    }
}

/// 通用 L1 闲置回收助手：窗口可见或受保护时清零计时，隐藏达到阈值后取出销毁
pub(crate) fn reap_if_idle_hidden<V>(
    slot: &mut Option<(AnyWindowHandle, Entity<V>)>,
    hidden_since: &mut Option<Instant>,
    title: &str,
    keep_alive: bool,
    now: Instant,
    delay: Duration,
    out: &mut Vec<AnyWindowHandle>,
) {
    if let Some((h, _)) = reap_slot_if_idle_hidden(
        slot,
        hidden_since,
        keep_alive,
        is_own_window_visible(title),
        now,
        delay,
    ) {
        out.push(h);
    }
}

/// 执行显式 L3 立即修剪：释放全部重视图缓存、销毁允许回收的隐藏窗口（严格尊重搜索常驻开关、息屏暂挂保护与 HDD 防抖），并收缩物理工作集
pub(crate) fn run_explicit_memory_trim(wins: &Rc<RefCell<OpenWindows>>, cfg: GpuiMemoryConfig, cx: &mut App) {
    let cfg = crate::memory_governor::effective_gpui_memory_config(cfg);
    let (settings_slot, search_slot, quicklook_slot, translator_slot) = {
        let g = wins.borrow();
        (g.settings.clone(), g.search.clone(), g.quicklook.clone(), g.translator.clone())
    };
    if let Some((h, v)) = settings_slot {
        let _ = h.update(cx, |_, _, cx| v.update(cx, |view, cx| view.release_transient_caches(cx)));
    }
    if let Some((h, v)) = search_slot {
        let _ = h.update(cx, |_, _, cx| v.update(cx, |view, cx| view.release_transient_caches(cx)));
    }
    if let Some((h, v)) = quicklook_slot {
        let _ = h.update(cx, |_, _, cx| v.update(cx, |view, cx| view.release_heavy_caches(cx)));
    }
    if let Some((h, v)) = translator_slot {
        let _ = h.update(cx, |_, _, cx| v.update(cx, |view, cx| view.release_transient_caches(cx)));
    }

    let settings_has_lease = wins
        .borrow()
        .settings
        .as_ref()
        .is_some_and(|(_, v)| v.read(cx).has_active_external_lease());

    let mut handles_to_destroy = Vec::new();
    {
        let mut g_ref = wins.borrow_mut();
        let g = &mut *g_ref;
        let keep_settings = should_keep_window_alive_on_trim(TITLE_SETTINGS, settings_has_lease);
        take_if_hidden(&mut g.settings, &mut g.settings_hidden_since, TITLE_SETTINGS, keep_settings, &mut handles_to_destroy);
        take_if_hidden(
            &mut g.tray,
            &mut g.tray_hidden_since,
            TRAY_WINDOW_TITLE,
            should_keep_window_alive_on_trim(TRAY_WINDOW_TITLE, false),
            &mut handles_to_destroy,
        );
        take_if_hidden(
            &mut g.superpanel,
            &mut g.superpanel_hidden_since,
            SUPERPANEL_WINDOW_TITLE,
            should_keep_window_alive_on_trim(SUPERPANEL_WINDOW_TITLE, false),
            &mut handles_to_destroy,
        );
        take_if_hidden(
            &mut g.reminder,
            &mut g.reminder_hidden_since,
            REMINDER_WINDOW_TITLE,
            should_keep_window_alive_on_trim(REMINDER_WINDOW_TITLE, false),
            &mut handles_to_destroy,
        );
        take_if_hidden(
            &mut g.todo_quick_add,
            &mut g.todo_quick_add_hidden_since,
            QUICK_ADD_WINDOW_TITLE,
            should_keep_window_alive_on_trim(QUICK_ADD_WINDOW_TITLE, false),
            &mut handles_to_destroy,
        );
        let keep_search = should_keep_window_alive_on_trim(TITLE_SEARCH, cfg.keep_search_resident);
        if let Some((h, _)) = take_slot_if_hidden(
            &mut g.search,
            &mut g.search_hidden_since,
            keep_search,
            is_own_window_visible(TITLE_SEARCH),
        ) {
            let _ = g.mark_search_hidden();
            handles_to_destroy.push(h);
        }
        take_if_hidden(
            &mut g.quicklook,
            &mut g.quicklook_hidden_since,
            QUICKLOOK_WINDOW_TITLE,
            should_keep_window_alive_on_trim(QUICKLOOK_WINDOW_TITLE, false),
            &mut handles_to_destroy,
        );
        take_if_hidden(
            &mut g.translator,
            &mut g.translator_hidden_since,
            TRANSLATOR_WINDOW_TITLE,
            should_keep_window_alive_on_trim(TRANSLATOR_WINDOW_TITLE, false),
            &mut handles_to_destroy,
        );
        {
            let mut cst = g.clipboard_state.borrow_mut();
            let keep_clipboard = should_keep_window_alive_on_trim(
                views::clipboard::role_host::CLIPBOARD_WINDOW_TITLE,
                false,
            );
            if let Some((h, _)) = take_slot_if_hidden(
                &mut cst.window,
                &mut g.clipboard_hidden_since,
                keep_clipboard,
                is_own_window_visible(views::clipboard::role_host::CLIPBOARD_WINDOW_TITLE),
            ) {
                views::clipboard::win32_bridge::set_active_hwnd(0);
                views::clipboard::win32_bridge::cleanup_thread_local_sinks();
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

/// 息屏期间允许无损暂停 DWM 合成、亮屏后自动恢复的自有可见窗口标题集合
pub(crate) fn managed_suspendable_titles() -> &'static [&'static str] {
    &[
        TITLE_SETTINGS,
        TITLE_SEARCH,
        TODO_WINDOW_TITLE,
        QUICKLOOK_WINDOW_TITLE,
        TRANSLATOR_WINDOW_TITLE,
        views::clipboard::role_host::CLIPBOARD_WINDOW_TITLE,
    ]
}

/// 后台 5 秒周期巡检：执行 L1 隐藏浮窗 SwapChain 精准销毁 + L2 全窗归零自动退场 / 空壳热待命修剪
pub(crate) fn run_memory_governance_tick(
    wins: &Rc<RefCell<OpenWindows>>,
    cfg: GpuiMemoryConfig,
    ipc_managed: bool,
    cx: &mut App,
) -> bool {
    let cfg = crate::memory_governor::effective_gpui_memory_config(cfg);
    let delays = crate::memory_governor::resolve_gpui_memory_delays(cfg);
    let now = Instant::now();
    let display_off = power_monitor::is_display_power_off();
    let _ = power_monitor::take_display_power_transition();
    // 息屏期间不等 45s/120s，立即销毁所有隐藏浮窗/次级窗口的 D3D11 SwapChain，杜绝无 vblank 下的 DWM 单核满载 (#367)
    let popup_delay = if display_off { Duration::ZERO } else { delays.popup_idle_destroy_delay };
    let quicklook_delay = if display_off { Duration::ZERO } else { delays.quicklook_idle_destroy_delay };
    let clipboard_delay = if display_off { Duration::ZERO } else { delays.clipboard_idle_destroy_delay };
    let search_delay = if display_off { Some(Duration::ZERO) } else { delays.search_idle_destroy_delay };
    let reminder_delay = if display_off { Duration::ZERO } else { Duration::from_secs(REMINDER_IDLE_DESTROY_SECS) };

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
        let mut g_ref = wins.borrow_mut();
        let g = &mut *g_ref;

        // 1~3.7 统一按闲置延迟回收已隐藏的浮窗与次级主窗（释放 D3D11 SwapChain）；
        // 若窗口因息屏前原本可见而被暂停合成（is_title_suspended_for_display_off），则 keep_alive=true 保留草稿与状态，
        // 其余息屏前原本已隐藏的窗口继续维持 0ms 立即销毁，守住 #367 零 DWM 满载目标。
        reap_if_idle_hidden(
            &mut g.tray,
            &mut g.tray_hidden_since,
            TRAY_WINDOW_TITLE,
            should_keep_window_alive_on_trim(TRAY_WINDOW_TITLE, false),
            now,
            popup_delay,
            &mut handles_to_destroy,
        );
        reap_if_idle_hidden(
            &mut g.superpanel,
            &mut g.superpanel_hidden_since,
            SUPERPANEL_WINDOW_TITLE,
            should_keep_window_alive_on_trim(SUPERPANEL_WINDOW_TITLE, false),
            now,
            popup_delay,
            &mut handles_to_destroy,
        );
        reap_if_idle_hidden(
            &mut g.reminder,
            &mut g.reminder_hidden_since,
            REMINDER_WINDOW_TITLE,
            should_keep_window_alive_on_trim(REMINDER_WINDOW_TITLE, false),
            now,
            reminder_delay,
            &mut handles_to_destroy,
        );
        reap_if_idle_hidden(
            &mut g.todo_quick_add,
            &mut g.todo_quick_add_hidden_since,
            QUICK_ADD_WINDOW_TITLE,
            should_keep_window_alive_on_trim(QUICK_ADD_WINDOW_TITLE, false),
            now,
            popup_delay,
            &mut handles_to_destroy,
        );
        reap_if_idle_hidden(
            &mut g.quicklook,
            &mut g.quicklook_hidden_since,
            QUICKLOOK_WINDOW_TITLE,
            should_keep_window_alive_on_trim(QUICKLOOK_WINDOW_TITLE, false),
            now,
            quicklook_delay,
            &mut handles_to_destroy,
        );
        reap_if_idle_hidden(
            &mut g.translator,
            &mut g.translator_hidden_since,
            TRANSLATOR_WINDOW_TITLE,
            should_keep_window_alive_on_trim(TRANSLATOR_WINDOW_TITLE, false),
            now,
            quicklook_delay,
            &mut handles_to_destroy,
        );
        reap_if_idle_hidden(
            &mut g.settings,
            &mut g.settings_hidden_since,
            TITLE_SETTINGS,
            should_keep_window_alive_on_trim(TITLE_SETTINGS, settings_has_lease),
            now,
            quicklook_delay,
            &mut handles_to_destroy,
        );
        {
            let mut cst = g.clipboard_state.borrow_mut();
            let had_clipboard_window = cst.window.is_some();
            reap_if_idle_hidden(
                &mut cst.window,
                &mut g.clipboard_hidden_since,
                views::clipboard::role_host::CLIPBOARD_WINDOW_TITLE,
                should_keep_window_alive_on_trim(
                    views::clipboard::role_host::CLIPBOARD_WINDOW_TITLE,
                    false,
                ),
                now,
                clipboard_delay,
                &mut handles_to_destroy,
            );
            if had_clipboard_window && cst.window.is_none() {
                views::clipboard::win32_bridge::set_active_hwnd(0);
                views::clipboard::win32_bridge::cleanup_thread_local_sinks();
            }
        }

        // 4. 检测并回收已隐藏的全局秒搜窗口（严格遵守 /search/keepWindowResident 开关与息屏可见暂挂保护）
        if g.search.is_some() {
            let keep_search = should_keep_window_alive_on_trim(TITLE_SEARCH, false);
            if let Some(delay) = search_delay {
                if let Some((h, _)) = reap_slot_if_idle_hidden(
                    &mut g.search,
                    &mut g.search_hidden_since,
                    keep_search,
                    is_own_window_visible(TITLE_SEARCH),
                    now,
                    delay,
                ) {
                    let _ = g.mark_search_hidden();
                    handles_to_destroy.push(h);
                }
            } else if keep_search || is_own_window_visible(TITLE_SEARCH) {
                g.search_hidden_since = None;
            }
        }

        // 5. 关窗冷路径一次性软修剪
        if let Some(trim_at) = g.pending_close_trim_at
            && now >= trim_at {
                g.pending_close_trim_at = None;
                should_soft_trim = true;
            }

        // 6. L2 全窗归零治理（仅托管 IPC 模式且无外部交互租约时生效，绝不影响独立预览调试窗或抓窗/录手势任务）
        if ipc_managed && !settings_has_lease && !g.has_any_window_or_opening() && handles_to_destroy.is_empty() {
            let gone_since = *g.all_windows_gone_since.get_or_insert(now);
            if display_off && !power_monitor::has_suspended_visible_windows() {
                should_graceful_exit = true;
            } else {
                match delays.zero_window_exit_delay {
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

    #[test]
    fn display_off_keeps_previously_visible_windows_alive_and_destroys_already_hidden_immediately() {
        let _guard = power_monitor::test_power_state_guard();
        power_monitor::reset_power_state_for_tests();

        let clipboard_title = views::clipboard::role_host::CLIPBOARD_WINDOW_TITLE;
        // 模拟息屏前：QuickLook / Settings / Search 处于可见态，Translator / Clipboard 已处于隐藏态
        power_monitor::apply_display_power_state_with(
            true,
            managed_suspendable_titles(),
            |title| {
                matches!(
                    title,
                    QUICKLOOK_WINDOW_TITLE | TITLE_SETTINGS | TITLE_SEARCH
                )
            },
            |_| true,
            || {},
        );
        assert!(power_monitor::is_display_power_off());

        let now = Instant::now();
        let mut quicklook_slot = Some("ql_handle");
        let mut quicklook_hidden_since = Some(now - Duration::from_secs(60));
        let mut translator_slot = Some("tr_handle");
        let mut translator_hidden_since = Some(now);
        let mut settings_slot = Some("settings_handle");
        let mut settings_hidden_since = Some(now - Duration::from_secs(60));
        let mut clipboard_slot = Some("clip_handle");
        let mut clipboard_hidden_since = Some(now);
        let mut search_slot = Some("search_handle");
        let mut search_hidden_since = Some(now - Duration::from_secs(60));

        // 1. L1 周期治理（息屏期间 delay = Duration::ZERO）：
        //    息屏前原本可见的 QuickLook / Settings / Search 均因 keep_alive=true 保活（仅暂停合成，不销毁草稿），
        //    而息屏前本就已隐藏的 Translator / Clipboard 仍保持 0ms 立即销毁。
        assert_eq!(
            reap_slot_if_idle_hidden(
                &mut quicklook_slot,
                &mut quicklook_hidden_since,
                should_keep_window_alive_on_trim(QUICKLOOK_WINDOW_TITLE, false),
                false,
                now,
                Duration::ZERO,
            ),
            None
        );
        assert_eq!(quicklook_slot, Some("ql_handle"));
        assert_eq!(quicklook_hidden_since, None);

        assert_eq!(
            reap_slot_if_idle_hidden(
                &mut settings_slot,
                &mut settings_hidden_since,
                should_keep_window_alive_on_trim(TITLE_SETTINGS, false),
                false,
                now,
                Duration::ZERO,
            ),
            None
        );
        assert_eq!(settings_slot, Some("settings_handle"));
        assert_eq!(settings_hidden_since, None);

        assert_eq!(
            reap_slot_if_idle_hidden(
                &mut search_slot,
                &mut search_hidden_since,
                should_keep_window_alive_on_trim(TITLE_SEARCH, false),
                false,
                now,
                Duration::ZERO,
            ),
            None
        );
        assert_eq!(search_slot, Some("search_handle"));
        assert_eq!(search_hidden_since, None);

        assert_eq!(
            reap_slot_if_idle_hidden(
                &mut translator_slot,
                &mut translator_hidden_since,
                should_keep_window_alive_on_trim(TRANSLATOR_WINDOW_TITLE, false),
                false,
                now,
                Duration::ZERO,
            ),
            Some("tr_handle")
        );
        assert_eq!(translator_slot, None);

        assert_eq!(
            reap_slot_if_idle_hidden(
                &mut clipboard_slot,
                &mut clipboard_hidden_since,
                should_keep_window_alive_on_trim(clipboard_title, false),
                false,
                now,
                Duration::ZERO,
            ),
            Some("clip_handle")
        );
        assert_eq!(clipboard_slot, None);

        // 2. L3 显式修剪（take_slot_if_hidden）：同样保护息屏前原本可见的窗口不被误杀
        assert_eq!(
            take_slot_if_hidden(
                &mut quicklook_slot,
                &mut quicklook_hidden_since,
                should_keep_window_alive_on_trim(QUICKLOOK_WINDOW_TITLE, false),
                false,
            ),
            None
        );
        assert_eq!(quicklook_slot, Some("ql_handle"));

        assert_eq!(
            take_slot_if_hidden(
                &mut search_slot,
                &mut search_hidden_since,
                should_keep_window_alive_on_trim(TITLE_SEARCH, false),
                false,
            ),
            None
        );
        assert_eq!(search_slot, Some("search_handle"));

        // 3. 验证 settings_has_lease 额外保活与未暂挂窗口 0ms 销毁
        let mut hidden_settings_with_lease = Some("settings_lease");
        let mut hidden_settings_since = Some(now);
        assert_eq!(
            take_slot_if_hidden(
                &mut hidden_settings_with_lease,
                &mut hidden_settings_since,
                should_keep_window_alive_on_trim(TITLE_SETTINGS, true),
                false,
            ),
            None
        );
        assert_eq!(hidden_settings_with_lease, Some("settings_lease"));

        // 4. 亮屏恢复后清除暂挂标题表，不再保留息屏保活标记
        power_monitor::apply_display_power_state_with(
            false,
            managed_suspendable_titles(),
            |_| false,
            |_| false,
            power_monitor::restore_suspended_visible_windows,
        );
        assert!(!power_monitor::is_display_power_off());
        assert!(!power_monitor::is_title_suspended_for_display_off(
            QUICKLOOK_WINDOW_TITLE
        ));
        assert!(!power_monitor::is_title_suspended_for_display_off(
            TITLE_SETTINGS
        ));
        assert!(!power_monitor::is_title_suspended_for_display_off(
            TITLE_SEARCH
        ));
    }
}
