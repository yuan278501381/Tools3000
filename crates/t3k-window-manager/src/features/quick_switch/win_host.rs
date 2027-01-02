// ─────────────────────────────────────────────────────────────────────────────
// features/quick_switch/win_host.rs — Quick Switch v2 Win32 调度与 Slint 视图桥接
// ─────────────────────────────────────────────────────────────────────────────

use super::{
    host_bounds_msg_id, is_transient_shell_staging_class,
    resolve_initial_alt_tab_index, resolve_quick_switch_preview_norm_rect,
    should_accept_mouse_hover_select, should_auto_commit_stale_alt_release,
    should_dismiss_on_focus_loss, should_refocus_quick_switch_on_transient_focus_loss,
    sort_entries_by_mru, update_mru_stack, CachedRgbaIcon, PersistentIconCache, ProcessIdentity,
    QuickSwitchDelegatedAction, RowActionKind, SwitchEntry, SwitchScope, COMMIT_FG_GRACE_MS,
    MAX_MRU_HISTORY, MIN_WIN_H_DIP, MIN_WIN_W_DIP, QUICK_SWITCH_HAS_QUERY, QUICK_SWITCH_IS_OPEN,
    QUICK_SWITCH_SEARCH_LOCKED,
};
use crate::core::app_icon::{
    compute_icon_target_px_for_dpi, extract_window_icon_fast_nonblocking_rgba8,
};
use crate::core::config::WindowKitConfig;
use crate::core::constants::{
    FILE_QUICKSWITCH_BOUNDS_RESULT, HOST_MESSAGE_WINDOW_CLASS, QS_MOD_ALT, QS_MOD_CTRL,
    QS_MOD_SHIFT, WM_WK_INTERNAL_SLINT_EVENT,
};
use crate::core::geometry::{
    clamp_finite_f32, clamp_i32_safe, RectI,
};
use crate::core::i18n::UiKey;
use crate::core::input_coherence;
use crate::core::json::JsonValue;
use crate::core::pinyin::score_window_match;
use crate::core::topology::{
    ensure_window_rect_on_live_monitors, NormalizedWorkRect, VirtualDesktopFilter,
};
use crate::core::win_utils::{
    activate_window_or_popup, clear_stale_phys_alt_bits, close_window_async, enumerate_monitors,
    enumerate_user_windows_with_vd_filter, extract_window_icon_rgba8_themed, format_recent_hook_diag,
    get_window_aumid, get_window_class_name, get_window_normal_placement_rect,
    get_window_process_info, is_phys_alt_held, is_uwp_frame_class, kill_window_process_safe,
    minimize_window_async, monitor_for_hwnd, monitor_for_point,
    spawn_process_with_elevation_policy, to_wide, write_text_file_atomic, MonitorInfo,
    WindowInfo,
};
use crate::pal::{
    overlay_ui_host, QuickSwitchRowData, QuickSwitchViewState, SharedGraphics, SlintThemeSpec,
    SlintUiEvent,
};
use crate::{wk_debug, wk_info};
use std::collections::HashMap;
use std::ffi::c_void;
use std::path::Path;
use std::sync::atomic::{AtomicU64, Ordering};
use std::sync::{Arc, Mutex};
use std::time::Instant;
use windows::core::PCWSTR;
use windows::Win32::Foundation::{HWND, LPARAM, POINT, WPARAM};
use windows::Win32::System::Threading::GetCurrentProcessId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    GetAsyncKeyState, VK_LBUTTON, VK_LMENU, VK_MENU, VK_RBUTTON, VK_RMENU,
};
use windows::Win32::UI::WindowsAndMessaging::{
    FindWindowW, GetAncestor, GetCursorPos, GetForegroundWindow, GetWindowLongPtrW,
    GetWindowThreadProcessId, IsWindow, PostMessageW, ShowWindowAsync, GA_ROOT, GWL_EXSTYLE,
    SW_MAXIMIZE, SW_MINIMIZE, SW_RESTORE, WS_EX_TOPMOST,
};

struct AsyncIconJob {
    hwnd_raw: isize,
    pid: u32,
    exe_path: String,
    class_name: String,
}

struct AsyncIconResult {
    session_gen: u64,
    icon_px: u32,
    dark_theme: bool,
    hwnd_raw: isize,
    pid: u32,
    shared_key: Option<String>,
    rgba: CachedRgbaIcon,
}

pub struct QuickSwitchManager {
    control_hwnd: HWND,
    icon_cache: HashMap<isize, (u32, u32, Vec<u8>)>,
    /// 跨会话有界两级 LRU 图标缓存（重复 Alt+Tab 0ms 瞬出图标，避免每次重抽 48 窗）
    persistent_icons: PersistentIconCache,
    /// 跨会话复用的 COM 虚拟桌面过滤器（消除每次 Alt+Tab 反复 CoCreateInstance）
    vd_filter: Option<VirtualDesktopFilter>,
    /// 后台非阻塞高清图标补齐通道与代次取消令牌
    async_icon_results: Arc<Mutex<Vec<AsyncIconResult>>>,
    async_icon_latest_gen: Arc<AtomicU64>,
    all_entries: Vec<SwitchEntry>,
    filtered: Vec<SwitchEntry>,
    selected_index: usize,
    search_query: String,
    search_mode: bool,
    opened_via_alt_tab: bool,
    scope: SwitchScope,
    scope_app_label: String,
    open: bool,
    /// 延迟显窗期标记（120ms 窗口内仅锁定真 MRU 目标不弹窗不抽图标，轻点 Alt+Tab <5ms 零闪屏直切）
    pending_reveal: bool,
    /// 当前活跃会话的单调递增代次令牌（与 ui_slint 共享校验，彻底消除冷创建延迟显窗抢焦乱序）
    session_gen: u64,
    /// Alt 释放防卡死看门狗连续抬起帧计数
    alt_up_watchdog_ticks: u8,
    opened_at: Option<Instant>,
    last_keyboard_nav_at: Option<Instant>,
    last_hover_cursor: Option<(i32, i32)>,
    window_rect: RectI,
    card_dpi: u32,
    list_width_ratio: f32,
    preview_desktop_pos_override: Option<bool>,
    monitors_snapshot: Vec<MonitorInfo>,
    active_mon_snapshot: Option<MonitorInfo>,
    /// 事件驱动真 MRU 前景历史栈（最新在前，免疫 TopMost 窗口打乱 Z-Order）
    mru_history: Vec<isize>,
    last_committed_hwnd: isize,
    last_committed_at: Option<Instant>,
}

impl QuickSwitchManager {
    pub fn new(control_hwnd: HWND) -> Self {
        Self {
            control_hwnd,
            icon_cache: HashMap::new(),
            persistent_icons: PersistentIconCache::new(),
            vd_filter: None,
            async_icon_results: Arc::new(Mutex::new(Vec::new())),
            async_icon_latest_gen: Arc::new(AtomicU64::new(0)),
            all_entries: Vec::new(),
            filtered: Vec::new(),
            selected_index: 0,
            search_query: String::new(),
            search_mode: false,
            opened_via_alt_tab: false,
            scope: SwitchScope::GlobalAll,
            scope_app_label: String::new(),
            open: false,
            pending_reveal: false,
            session_gen: 0,
            alt_up_watchdog_ticks: 0,
            opened_at: None,
            last_keyboard_nav_at: None,
            last_hover_cursor: None,
            window_rect: RectI::from_xywh(200, 140, 1080, 620),
            card_dpi: 96,
            list_width_ratio: 0.30,
            preview_desktop_pos_override: None,
            monitors_snapshot: Vec::new(),
            active_mon_snapshot: None,
            mru_history: Vec::with_capacity(MAX_MRU_HISTORY),
            last_committed_hwnd: 0,
            last_committed_at: None,
        }
    }

    /// 启动时用当前前台窗口预热 MRU 栈首位
    pub fn seed_initial_mru(&mut self) {
        let fg = unsafe { GetForegroundWindow() };
        self.record_foreground_hwnd(fg);
    }

    /// 记录 EVENT_SYSTEM_FOREGROUND 真实前景切换（忽略 WindowKit 自身窗口，规范化至 GA_ROOT 顶层窗）
    pub fn record_foreground_hwnd(&mut self, hwnd: HWND) {
        if hwnd.0.is_null() {
            return;
        }
        let root = unsafe {
            let r = GetAncestor(hwnd, GA_ROOT);
            if r.0.is_null() { hwnd } else { r }
        };
        let mut pid = 0u32;
        unsafe {
            let _ = GetWindowThreadProcessId(root, Some(&mut pid));
            if pid == 0 || pid == GetCurrentProcessId() {
                return;
            }
        }
        let cls = get_window_class_name(root);
        if is_transient_shell_staging_class(&cls) {
            return;
        }
        update_mru_stack(&mut self.mru_history, root.0 as isize);
    }

    /// 收到外部真实用户窗口切换（EVENT_SYSTEM_FOREGROUND）时：若零抢焦导航面板正打开且用户点击了外部窗口，顺滑收起面板
    pub fn on_external_foreground_changed(&mut self, hwnd: HWND, trace_id: &str) -> bool {
        if !self.is_visible() || hwnd.0.is_null() {
            return false;
        }
        let root = unsafe {
            let r = GetAncestor(hwnd, GA_ROOT);
            if r.0.is_null() { hwnd } else { r }
        };
        let mut pid = 0u32;
        unsafe {
            let _ = GetWindowThreadProcessId(root, Some(&mut pid));
            if pid == 0 || pid == GetCurrentProcessId() {
                return false;
            }
        }
        let cls = get_window_class_name(root);
        if is_transient_shell_staging_class(&cls) {
            return false;
        }
        let elapsed = self
            .opened_at
            .map(|t| t.elapsed().as_millis())
            .unwrap_or(u128::MAX);
        if elapsed < 220 {
            return false;
        }
        let mouse_down = unsafe {
            ((GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0)
                || ((GetAsyncKeyState(VK_RBUTTON.0 as i32) as u16 & 0x8000) != 0)
        };
        let alt_held = unsafe {
            ((GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0)
                || ((GetAsyncKeyState(VK_LMENU.0 as i32) as u16 & 0x8000) != 0)
                || ((GetAsyncKeyState(VK_RMENU.0 as i32) as u16 & 0x8000) != 0)
        } || is_phys_alt_held();
        if mouse_down || !alt_held || self.search_mode {
            wk_debug!(
                trace_id,
                "quickSwitch",
                "closing QuickSwitch on external foreground switch hwnd=0x{:x} cls={} elapsed={}ms mouse_down={} alt_held={}",
                root.0 as isize,
                cls,
                elapsed,
                mouse_down,
                alt_held
            );
            self.close_and_release(trace_id);
            return true;
        }
        false
    }

    /// 零抢焦模式下点击面板外部空白/桌面时立即取消关闭（面板内部点击交给 Slint TouchArea 处理）
    pub fn handle_outside_mouse_click(&mut self, x: i32, y: i32, trace_id: &str) -> bool {
        if !self.is_visible() {
            return false;
        }
        let r = self.window_rect;
        if x >= r.left && x < r.right && y >= r.top && y < r.bottom {
            return false;
        }
        wk_debug!(
            trace_id,
            "quickSwitch",
            "closing QuickSwitch on outside click ({},{}) rect=({},{},{},{})",
            x,
            y,
            r.left,
            r.top,
            r.right,
            r.bottom
        );
        self.close_and_release(trace_id);
        true
    }

    /// 窗口销毁时从 MRU 历史移除，防止旧 HWND 句柄复用误排前
    pub fn on_window_destroyed(&mut self, hwnd: HWND) {
        let raw = hwnd.0 as isize;
        if raw != 0 {
            self.mru_history.retain(|&h| h != raw);
            if self.last_committed_hwnd == raw {
                self.last_committed_hwnd = 0;
                self.last_committed_at = None;
            }
        }
    }

    fn record_committed_target(&mut self, target_raw: isize) {
        if target_raw != 0 {
            update_mru_stack(&mut self.mru_history, target_raw);
            self.last_committed_hwnd = target_raw;
            self.last_committed_at = Some(Instant::now());
        }
    }

    fn resolve_effective_foreground_raw(&self) -> isize {
        let fg = unsafe { GetForegroundWindow() };
        let fg_root = if !fg.0.is_null() {
            let r = unsafe { GetAncestor(fg, GA_ROOT) };
            let chosen = if r.0.is_null() { fg } else { r };
            let mut pid = 0u32;
            unsafe {
                let _ = GetWindowThreadProcessId(chosen, Some(&mut pid));
                if pid != 0 && pid != GetCurrentProcessId() {
                    chosen.0 as isize
                } else {
                    0
                }
            }
        } else {
            0
        };
        if self.last_committed_hwnd != 0
            && let Some(t) = self.last_committed_at
                && t.elapsed().as_millis() <= COMMIT_FG_GRACE_MS
                    && unsafe { IsWindow(Some(HWND(self.last_committed_hwnd as *mut c_void))).as_bool() }
                {
                    // 极速乒乓期（<120ms）：若系统前景尚未完成异步切换，以刚提交目标为有效前景，确保二连敲稳切回原窗
                    if fg_root == 0 || fg_root != self.last_committed_hwnd {
                        return self.last_committed_hwnd;
                    }
                }
        fg_root
    }

    /// 刷新键盘导航时间戳与当前物理光标坐标，彻底阻断静止/微抖鼠标把 Tab 切项抢回第 1 行
    fn mark_keyboard_navigation(&mut self) {
        let mut pt = POINT::default();
        if unsafe { GetCursorPos(&mut pt) }.is_ok() {
            self.last_hover_cursor = Some((pt.x, pt.y));
        }
        self.last_keyboard_nav_at = Some(Instant::now());
    }

    pub fn set_control_hwnd(&mut self, _hwnd: HWND) {}

    pub fn is_open(&self) -> bool {
        self.open
    }

    /// 面板是否已真正呈现到屏幕上（PendingReveal 延迟显窗期为 false）
    pub fn is_visible(&self) -> bool {
        self.open && !self.pending_reveal
    }

    /// 是否处于 120ms 延迟显窗期（轻点 Alt+Tab 零闪屏直切态）
    pub fn is_pending_reveal(&self) -> bool {
        self.open && self.pending_reveal
    }

    pub fn has_active_animation(&self) -> bool {
        // 仅在 Alt+Tab 非搜索锁定态活跃期间启用 12ms 极轻量 Alt 释放防卡死看门狗，关闭瞬间即停表保持静止 0% CPU
        self.open && self.opened_via_alt_tab && !self.search_mode
    }

    /// 极轻量 Alt 释放防卡死看门狗：若物理 Alt 抬起事件被安全桌面/UAC/壳层意外吞噬，
    /// 连续 4 帧（≈48ms）确认物理 Alt 已释放即自愈清理残留位并自动提交切窗，物理杜绝卡死！
    pub fn tick_alt_release_watchdog(&mut self) -> QuickSwitchDelegatedAction {
        if !self.open || !self.opened_via_alt_tab || self.search_mode {
            self.alt_up_watchdog_ticks = 0;
            return QuickSwitchDelegatedAction::None;
        }
        let elapsed = self
            .opened_at
            .map(|t| t.elapsed().as_millis())
            .unwrap_or(0);
        let async_alt_down = unsafe {
            ((GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0)
                || ((GetAsyncKeyState(VK_LMENU.0 as i32) as u16 & 0x8000) != 0)
                || ((GetAsyncKeyState(VK_RMENU.0 as i32) as u16 & 0x8000) != 0)
        };
        let (should_commit, next_ticks) = should_auto_commit_stale_alt_release(
            self.opened_via_alt_tab,
            self.search_mode,
            elapsed,
            async_alt_down,
            self.alt_up_watchdog_ticks,
        );
        self.alt_up_watchdog_ticks = next_ticks;
        if should_commit {
            let trace_id = crate::core::logger::next_trace_id("qs");
            clear_stale_phys_alt_bits();
            wk_debug!(
                &trace_id,
                "quickSwitch",
                "auto-committed QuickSwitch via Alt-up watchdog (elapsed={}ms pending={} {})",
                elapsed,
                self.pending_reveal,
                format_recent_hook_diag(12)
            );
            return self.on_alt_released(&trace_id);
        }
        QuickSwitchDelegatedAction::None
    }

    pub fn tick_animation(
        &mut self,
        _cfg: &WindowKitConfig,
        _gfx: Option<&SharedGraphics>,
    ) -> bool {
        self.has_active_animation()
    }

    fn effective_desktop_preview(&self, cfg: &WindowKitConfig) -> bool {
        self.preview_desktop_pos_override
            .unwrap_or(cfg.quick_switch.preview_in_desktop_position)
    }

    /// 轨道 A：响应全局 Alt+Tab / Alt+Shift+Tab
    /// - 首次触发进入 120ms PendingReveal 轻量态（零闪屏快切 A <-> B）；
    /// - 若 120ms 内用户连续按下第 2 记 Tab，立即步进并秒出完整双栏面板。
    pub fn on_alt_tab_step(
        &mut self,
        reverse: bool,
        tray_windows: &[(HWND, String)],
        cfg: &WindowKitConfig,
        _gfx: Option<&SharedGraphics>,
        trace_id: &str,
    ) {
        if !self.open {
            self.open_card(
                true,
                reverse,
                SwitchScope::GlobalAll,
                true,
                tray_windows,
                cfg,
                trace_id,
            );
        } else if self.pending_reveal {
            self.step_selection_data_only(if reverse { -1 } else { 1 });
            let _ = self.reveal_pending_card(cfg, trace_id);
        } else {
            self.step_selection(if reverse { -1 } else { 1 }, cfg);
            wk_debug!(
                trace_id,
                "quickSwitch",
                "stepped GlobalAll sel={}/{} rev={}",
                self.selected_index,
                self.filtered.len(),
                reverse
            );
        }
    }

    /// 轨道 B：响应同应用切窗 Alt+` / Alt+Shift+`（同样享有 120ms 零闪屏同应用双窗乒乓快切）。
    /// 注：低级键盘钩子在触发前已通过 [`is_jis_hankaku_zenkaku_conflict`] 自动避让日语 IME / JIS 键盘 `Alt+半角/全角`（`VK_OEM_3` / `0xC0`, scan `0x29`）。
    pub fn on_same_app_step(
        &mut self,
        reverse: bool,
        cfg: &WindowKitConfig,
        _gfx: Option<&SharedGraphics>,
        trace_id: &str,
    ) {
        if !self.open {
            self.open_card(true, reverse, SwitchScope::SameApp, true, &[], cfg, trace_id);
        } else if self.pending_reveal {
            self.step_selection_data_only(if reverse { -1 } else { 1 });
            let _ = self.reveal_pending_card(cfg, trace_id);
        } else {
            self.step_selection(if reverse { -1 } else { 1 }, cfg);
            wk_debug!(
                trace_id,
                "quickSwitch",
                "stepped SameApp sel={}/{} rev={}",
                self.selected_index,
                self.filtered.len(),
                reverse
            );
        }
    }

    /// Action 13: 程序化开关 QuickSwitch
    /// - 若通过含 Alt 的自定义热键按住触发：自动识别为 Alt 速切会话（继续按 Tab 选窗，松手自动切换）；
    /// - 若无 Alt（如普通快捷键或点击「立即体验」）：立刻展示面板进入浏览选择态（支持空格/回车单手切换与拼音过滤）。
    pub fn toggle_programmatic(
        &mut self,
        tray_windows: &[(HWND, String)],
        cfg: &WindowKitConfig,
        _gfx: Option<&SharedGraphics>,
        trace_id: &str,
    ) -> bool {
        if self.open {
            self.close_and_release(trace_id);
            true
        } else {
            let alt_held = unsafe { (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 };
            self.open_card(
                alt_held,
                false,
                SwitchScope::GlobalAll,
                false,
                tray_windows,
                cfg,
                trace_id,
            );
            false
        }
    }

    /// 主题或强调色热变更时实时同步已打开的卡片
    pub fn refresh_theme_if_open(&self, cfg: &WindowKitConfig) {
        if self.is_visible() {
            self.push_to_slint(cfg, false, true);
        }
    }

    /// 置顶状态变更后立刻重刷列表项置顶徽标与 Dock 按钮可用态
    pub fn refresh_items_after_pin_change(&self, cfg: &WindowKitConfig) {
        if self.is_visible() {
            self.push_to_slint(cfg, false, true);
        }
    }

    /// 多屏拔插/分辨率改变自愈
    pub fn on_topology_changed(&mut self, cfg: &WindowKitConfig, _gfx: Option<&SharedGraphics>) {
        if !self.is_visible() {
            return;
        }
        self.monitors_snapshot = enumerate_monitors();
        let safe = ensure_window_rect_on_live_monitors(
            &cfg.quick_switch.custom_monitor_id,
            cfg.quick_switch.custom_rel_rect,
            self.window_rect.width(),
            self.window_rect.height(),
            self.monitors_snapshot.first(),
            &self.monitors_snapshot,
        );
        self.window_rect = safe;
        self.push_to_slint(cfg, true, false);
    }

    /// 同步搜索锁定态与查询非空态至原子变量及 64B 跨进程共享协调区
    fn sync_hook_search_flags(&self) {
        QUICK_SWITCH_SEARCH_LOCKED.store(self.open && self.search_mode, Ordering::Release);
        QUICK_SWITCH_HAS_QUERY.store(
            self.open && !self.search_query.is_empty(),
            Ordering::Release,
        );
        input_coherence::set_quick_switch_flags(self.open, self.search_mode);
    }

    /// 响应 Alt 键抬起：若未进入搜索/浏览锁定态且由 Alt+Tab 或 Alt+` 打开，立即切换目标窗口
    pub fn on_alt_released(&mut self, trace_id: &str) -> QuickSwitchDelegatedAction {
        if !self.open || !self.opened_via_alt_tab || self.search_mode {
            wk_debug!(
                trace_id,
                "quickSwitch",
                "alt released ignored (open={} pending={} via_alt_tab={} search_mode={})",
                self.open,
                self.pending_reveal,
                self.opened_via_alt_tab,
                self.search_mode
            );
            return QuickSwitchDelegatedAction::None;
        }
        self.commit_selected_and_close(trace_id)
    }

    /// 接收来自独立低级键盘钩子线程的直通快捷按键（0 焦点竞争，彻底消灭 1-9、空格单手切窗与按住 Alt 搜索失灵）
    pub fn handle_hook_key(
        &mut self,
        vk: u16,
        mod_mask: u32,
        cfg: &WindowKitConfig,
        trace_id: &str,
    ) -> QuickSwitchDelegatedAction {
        if !self.open {
            return QuickSwitchDelegatedAction::None;
        }
        let alt = (mod_mask & QS_MOD_ALT) != 0;
        let ctrl = (mod_mask & QS_MOD_CTRL) != 0;
        let shift = (mod_mask & QS_MOD_SHIFT) != 0;

        // 1. 编号 1-9 直达（主键盘 0x31..=0x39 与小键盘 0x61..=0x69；PendingReveal 期亦可零闪屏直达）
        let digit = if (0x31..=0x39).contains(&vk) {
            Some((vk - 0x30) as usize)
        } else if (0x61..=0x69).contains(&vk) {
            Some((vk - 0x60) as usize)
        } else {
            None
        };
        if let Some(d) = digit {
            if (alt || ctrl || self.search_query.is_empty())
                && d >= 1 && d - 1 < self.filtered.len() {
                    self.selected_index = d - 1;
                    return self.commit_selected_and_close(trace_id);
                }
            return QuickSwitchDelegatedAction::None;
        }

        // 2. 导航 / 确认 / 取消
        match vk {
            0x09 /* VK_TAB */ => {
                if self.pending_reveal {
                    self.step_selection_data_only(if shift { -1 } else { 1 });
                    let _ = self.reveal_pending_card(cfg, trace_id);
                } else {
                    self.step_selection(if shift { -1 } else { 1 }, cfg);
                }
                return QuickSwitchDelegatedAction::None;
            }
            0x26 /* VK_UP */ => {
                if self.pending_reveal {
                    self.step_selection_data_only(-1);
                    let _ = self.reveal_pending_card(cfg, trace_id);
                } else {
                    self.step_selection(-1, cfg);
                }
                return QuickSwitchDelegatedAction::None;
            }
            0x28 /* VK_DOWN */ => {
                if self.pending_reveal {
                    self.step_selection_data_only(1);
                    let _ = self.reveal_pending_card(cfg, trace_id);
                } else {
                    self.step_selection(1, cfg);
                }
                return QuickSwitchDelegatedAction::None;
            }
            0x0D /* VK_RETURN */ => {
                return self.commit_selected_and_close(trace_id);
            }
            0x20 /* VK_SPACE */ => {
                // 窗口选择态（无输入词）或按住 Alt 浏览态：空格直接确认切窗，实现左手单手流畅操作！
                if alt || self.search_query.is_empty() {
                    return self.commit_selected_and_close(trace_id);
                }
                return QuickSwitchDelegatedAction::None;
            }
            0x1B /* VK_ESCAPE */ => {
                if !self.search_query.is_empty() {
                    self.search_query.clear();
                    self.apply_filter(cfg);
                    self.sync_hook_search_flags();
                    self.mark_keyboard_navigation();
                    if self.is_visible() {
                        self.push_to_slint(cfg, false, true);
                    }
                    return QuickSwitchDelegatedAction::None;
                }
                self.close_and_release(trace_id);
                return QuickSwitchDelegatedAction::Closed;
            }
            0x08 /* VK_BACK */ => {
                if !self.search_query.is_empty() {
                    self.search_query.pop();
                    self.search_mode = true;
                    self.apply_filter(cfg);
                    self.sync_hook_search_flags();
                    self.mark_keyboard_navigation();
                    if self.pending_reveal {
                        let _ = self.reveal_pending_card(cfg, trace_id);
                    } else {
                        self.push_to_slint(cfg, false, true);
                    }
                    overlay_ui_host().focus_quick_switch_search(self.session_gen);
                }
                return QuickSwitchDelegatedAction::None;
            }
            0xBF /* VK_OEM_2 '/' */ => {
                // 按住 Alt 时敲 /：立即锁定搜索模式、显现面板并强聚焦输入框，松手继续打中文/拼音！
                self.search_mode = true;
                self.sync_hook_search_flags();
                if self.pending_reveal {
                    let _ = self.reveal_pending_card(cfg, trace_id);
                } else {
                    self.push_to_slint(cfg, false, false);
                }
                overlay_ui_host().focus_quick_switch_search(self.session_gen);
                return QuickSwitchDelegatedAction::None;
            }
            0x2E /* VK_DELETE */ if self.search_query.is_empty() => {
                self.search_mode = true;
                self.sync_hook_search_flags();
                self.execute_row_action_on_index(
                    self.selected_index,
                    RowActionKind::Close,
                    cfg,
                    trace_id,
                );
                return QuickSwitchDelegatedAction::None;
            }
            0x73 /* VK_F4 */ => {
                self.search_mode = true;
                self.sync_hook_search_flags();
                self.execute_row_action_on_index(
                    self.selected_index,
                    RowActionKind::Close,
                    cfg,
                    trace_id,
                );
                return QuickSwitchDelegatedAction::None;
            }
            0x74 /* VK_F5 */ => {
                self.search_mode = true;
                self.sync_hook_search_flags();
                self.execute_row_action_on_index(
                    self.selected_index,
                    RowActionKind::Minimize,
                    cfg,
                    trace_id,
                );
                return QuickSwitchDelegatedAction::None;
            }
            0x75 /* VK_F6 */ => {
                self.search_mode = true;
                self.sync_hook_search_flags();
                self.show_cmd_selected(SW_MAXIMIZE, cfg);
                return QuickSwitchDelegatedAction::None;
            }
            0x76 /* VK_F7 */ => {
                self.search_mode = true;
                self.sync_hook_search_flags();
                self.show_cmd_selected(SW_RESTORE, cfg);
                return QuickSwitchDelegatedAction::None;
            }
            0x77 /* VK_F8 */ => {
                self.search_mode = true;
                self.sync_hook_search_flags();
                self.execute_row_action_on_index(
                    self.selected_index,
                    RowActionKind::Kill,
                    cfg,
                    trace_id,
                );
                return QuickSwitchDelegatedAction::None;
            }
            0x78 /* VK_F9 */ => {
                self.search_mode = true;
                self.sync_hook_search_flags();
                self.launch_new_instance_selected(trace_id);
                return QuickSwitchDelegatedAction::None;
            }
            _ => {}
        }

        // 2.5 零抢焦模式下的 Ctrl 组合窗口管理动作（Ctrl+P 置顶 / Ctrl+Z 下一分屏 / Ctrl+T 托盘 / Ctrl+W 关闭）
        if ctrl && !alt {
            match vk {
                0x50 /* 'P' */ => {
                    if let Some(entry) = self.filtered.get(self.selected_index)
                        && !entry.is_tray_hidden
                    {
                        self.search_mode = true;
                        self.sync_hook_search_flags();
                        return QuickSwitchDelegatedAction::TogglePinWindow(
                            entry.info.hwnd.0 as isize,
                        );
                    }
                    return QuickSwitchDelegatedAction::None;
                }
                0x5A /* 'Z' */ => {
                    if let Some(entry) = self.filtered.get(self.selected_index)
                        && !entry.is_tray_hidden
                    {
                        self.search_mode = true;
                        self.sync_hook_search_flags();
                        return QuickSwitchDelegatedAction::MoveWindowToNextZone(
                            entry.info.hwnd.0 as isize,
                        );
                    }
                    return QuickSwitchDelegatedAction::None;
                }
                0x54 /* 'T' */ => {
                    if let Some(entry) = self.filtered.get(self.selected_index).cloned() {
                        self.search_mode = true;
                        self.sync_hook_search_flags();
                        if entry.is_tray_hidden {
                            let raw = entry.info.hwnd.0 as isize;
                            self.close_and_release(trace_id);
                            return QuickSwitchDelegatedAction::RestoreTrayWindowAndClose(raw);
                        }
                        let hwnd_raw = entry.info.hwnd.0 as isize;
                        self.all_entries
                            .retain(|e| e.info.hwnd.0 as isize != hwnd_raw);
                        self.apply_filter(cfg);
                        self.push_to_slint(cfg, false, true);
                        return QuickSwitchDelegatedAction::MinimizeWindowToTray(hwnd_raw);
                    }
                    return QuickSwitchDelegatedAction::None;
                }
                0x57 /* 'W' */ => {
                    self.search_mode = true;
                    self.sync_hook_search_flags();
                    self.execute_row_action_on_index(
                        self.selected_index,
                        RowActionKind::Close,
                        cfg,
                        trace_id,
                    );
                    return QuickSwitchDelegatedAction::None;
                }
                _ => {}
            }
        }

        // 3. 按住 Alt 或未聚焦搜索框时直接敲字母 A-Z：无缝进入锁定搜索态并写入首字母立即过滤！
        if !ctrl && (0x41..=0x5A).contains(&vk) {
            let ch = if shift {
                (vk as u8) as char
            } else {
                ((vk as u8) + 32) as char
            };
            self.search_mode = true;
            if self.search_query.chars().count() < 48 {
                self.search_query.push(ch);
            }
            self.apply_filter(cfg);
            self.sync_hook_search_flags();
            self.mark_keyboard_navigation();
            if self.pending_reveal {
                let _ = self.reveal_pending_card(cfg, trace_id);
            } else {
                self.push_to_slint(cfg, false, true);
            }
            overlay_ui_host().focus_quick_switch_search(self.session_gen);
        }
        QuickSwitchDelegatedAction::None
    }

    /// 处理 Slint QuickSwitchWindow 回传的全部键盘/鼠标/拖缩事件
    pub fn handle_slint_event(
        &mut self,
        ev: &SlintUiEvent,
        cfg: &mut WindowKitConfig,
        config_dir: &Path,
        trace_id: &str,
    ) -> QuickSwitchDelegatedAction {
        if !self.open {
            return QuickSwitchDelegatedAction::None;
        }
        match ev {
            SlintUiEvent::QsSelectRow(idx) => {
                let mut pt = POINT::default();
                let cur_cursor = if unsafe { GetCursorPos(&mut pt) }.is_ok() {
                    (pt.x, pt.y)
                } else {
                    self.last_hover_cursor.unwrap_or((0, 0))
                };
                if !should_accept_mouse_hover_select(
                    self.last_keyboard_nav_at,
                    self.last_hover_cursor,
                    cur_cursor,
                    Instant::now(),
                ) {
                    return QuickSwitchDelegatedAction::None;
                }
                // 鼠标发生真实位移并越过防抖期 -> 交还给鼠标平滑浏览，后续跨行无粘滞
                self.last_keyboard_nav_at = None;
                self.last_hover_cursor = None;
                let uidx = (*idx).max(0) as usize;
                if uidx < self.filtered.len() && uidx != self.selected_index {
                    self.selected_index = uidx;
                    self.push_to_slint(cfg, false, false);
                }
                QuickSwitchDelegatedAction::None
            }
            SlintUiEvent::QsActivateRow(idx) => {
                let uidx = (*idx).max(0) as usize;
                if uidx < self.filtered.len() {
                    self.selected_index = uidx;
                    return self.commit_selected_and_close(trace_id);
                }
                QuickSwitchDelegatedAction::None
            }
            SlintUiEvent::QsCloseRow(idx) => {
                let uidx = (*idx).max(0) as usize;
                self.search_mode = true;
                self.sync_hook_search_flags();
                self.execute_row_action_on_index(uidx, RowActionKind::Close, cfg, trace_id);
                QuickSwitchDelegatedAction::None
            }
            SlintUiEvent::QsFilterChanged(text) => {
                self.search_mode = true;
                self.search_query = text.chars().take(48).collect();
                self.apply_filter(cfg);
                self.sync_hook_search_flags();
                self.mark_keyboard_navigation();
                self.push_to_slint(cfg, false, true);
                QuickSwitchDelegatedAction::None
            }
            SlintUiEvent::QsClearFilter => {
                self.search_query.clear();
                self.apply_filter(cfg);
                self.sync_hook_search_flags();
                self.mark_keyboard_navigation();
                self.push_to_slint(cfg, false, true);
                QuickSwitchDelegatedAction::None
            }
            SlintUiEvent::QsSearchEngaged => {
                self.search_mode = true;
                self.alt_up_watchdog_ticks = 0;
                self.sync_hook_search_flags();
                self.push_to_slint(cfg, false, false);
                overlay_ui_host().focus_quick_switch_search(self.session_gen);
                QuickSwitchDelegatedAction::None
            }
            SlintUiEvent::QsAction(act) => {
                self.search_mode = true;
                self.sync_hook_search_flags();
                match act.as_str() {
                    "close" => {
                        self.execute_row_action_on_index(
                            self.selected_index,
                            RowActionKind::Close,
                            cfg,
                            trace_id,
                        );
                        QuickSwitchDelegatedAction::None
                    }
                    "minimize" => {
                        self.execute_row_action_on_index(
                            self.selected_index,
                            RowActionKind::Minimize,
                            cfg,
                            trace_id,
                        );
                        QuickSwitchDelegatedAction::None
                    }
                    "maximize" => {
                        self.show_cmd_selected(SW_MAXIMIZE, cfg);
                        QuickSwitchDelegatedAction::None
                    }
                    "restore" => {
                        self.show_cmd_selected(SW_RESTORE, cfg);
                        QuickSwitchDelegatedAction::None
                    }
                    "kill" => {
                        self.execute_row_action_on_index(
                            self.selected_index,
                            RowActionKind::Kill,
                            cfg,
                            trace_id,
                        );
                        QuickSwitchDelegatedAction::None
                    }
                    "new" => {
                        self.launch_new_instance_selected(trace_id);
                        QuickSwitchDelegatedAction::None
                    }
                    "pin" => {
                        if let Some(entry) = self.filtered.get(self.selected_index)
                            && !entry.is_tray_hidden
                        {
                            let ex = unsafe {
                                GetWindowLongPtrW(entry.info.hwnd, GWL_EXSTYLE) as u32
                            };
                            let is_currently_topmost = (ex & WS_EX_TOPMOST.0) != 0;
                            if crate::features::always_on_top::should_allow_topmost_toggle(
                                cfg.features.always_on_top,
                                is_currently_topmost,
                            ) {
                                return QuickSwitchDelegatedAction::TogglePinWindow(
                                    entry.info.hwnd.0 as isize,
                                );
                            }
                        }
                        QuickSwitchDelegatedAction::None
                    }
                    "zone" => {
                        if let Some(entry) = self.filtered.get(self.selected_index)
                            && !entry.is_tray_hidden {
                                return QuickSwitchDelegatedAction::MoveWindowToNextZone(
                                    entry.info.hwnd.0 as isize,
                                );
                            }
                        QuickSwitchDelegatedAction::None
                    }
                    "tray" => {
                        if let Some(entry) = self.filtered.get(self.selected_index).cloned() {
                            if entry.is_tray_hidden {
                                let raw = entry.info.hwnd.0 as isize;
                                self.close_and_release(trace_id);
                                return QuickSwitchDelegatedAction::RestoreTrayWindowAndClose(raw);
                            } else {
                                let hwnd_raw = entry.info.hwnd.0 as isize;
                                self.all_entries
                                    .retain(|e| e.info.hwnd.0 as isize != hwnd_raw);
                                self.apply_filter(cfg);
                                self.push_to_slint(cfg, false, true);
                                return QuickSwitchDelegatedAction::MinimizeWindowToTray(hwnd_raw);
                            }
                        }
                        QuickSwitchDelegatedAction::None
                    }
                    "toggle_desktop_preview" => {
                        let next = !self.effective_desktop_preview(cfg);
                        self.preview_desktop_pos_override = Some(next);
                        cfg.quick_switch.preview_in_desktop_position = next;
                        self.push_to_slint(cfg, false, false);
                        QuickSwitchDelegatedAction::None
                    }
                    _ => QuickSwitchDelegatedAction::None,
                }
            }
            SlintUiEvent::QsKeyCommand { key, shift } => match key.as_str() {
                "up" => {
                    self.step_selection(-1, cfg);
                    QuickSwitchDelegatedAction::None
                }
                "down" => {
                    self.step_selection(1, cfg);
                    QuickSwitchDelegatedAction::None
                }
                "tab" => {
                    self.step_selection(if *shift { -1 } else { 1 }, cfg);
                    QuickSwitchDelegatedAction::None
                }
                "enter" | "space" => self.commit_selected_and_close(trace_id),
                "escape" => {
                    if !self.search_query.is_empty() {
                        self.search_query.clear();
                        self.apply_filter(cfg);
                        self.mark_keyboard_navigation();
                        self.push_to_slint(cfg, false, true);
                        QuickSwitchDelegatedAction::None
                    } else {
                        self.close_and_release(trace_id);
                        QuickSwitchDelegatedAction::Closed
                    }
                }
                k if k.starts_with("digit_") => {
                    if let Ok(d) = k[6..].parse::<usize>()
                        && (1..=9).contains(&d) && d - 1 < self.filtered.len() {
                            self.selected_index = d - 1;
                            return self.commit_selected_and_close(trace_id);
                        }
                    QuickSwitchDelegatedAction::None
                }
                _ => QuickSwitchDelegatedAction::None,
            },
            SlintUiEvent::QsDismissed => {
                let elapsed = self
                    .opened_at
                    .map(|t| t.elapsed().as_millis())
                    .unwrap_or(u128::MAX);
                let alt_held = unsafe { (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0 }
                    || is_phys_alt_held();
                let mouse_down = unsafe {
                    ((GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0)
                        || ((GetAsyncKeyState(VK_RBUTTON.0 as i32) as u16 & 0x8000) != 0)
                };
                let fg = unsafe { GetForegroundWindow() };
                let fg_cls = if !fg.0.is_null() {
                    get_window_class_name(fg)
                } else {
                    String::from("NULL")
                };
                let (fg_pid, fg_proc, _) = if !fg.0.is_null() {
                    get_window_process_info(fg)
                } else {
                    (0, String::from("none"), String::new())
                };
                let hook_diag = format_recent_hook_diag(12);
                if !should_dismiss_on_focus_loss(
                    elapsed,
                    self.opened_via_alt_tab,
                    self.search_mode,
                    alt_held,
                    mouse_down,
                ) {
                    wk_debug!(
                        trace_id,
                        "quickSwitch",
                        "ignored transient focus loss while Alt held (elapsed={}ms fg=0x{:x} cls={} proc={}({}) {})",
                        elapsed,
                        fg.0 as isize,
                        fg_cls,
                        fg_proc,
                        fg_pid,
                        hook_diag
                    );
                    if should_refocus_quick_switch_on_transient_focus_loss(
                        self.search_mode,
                        alt_held,
                        mouse_down,
                    ) {
                        overlay_ui_host().focus_quick_switch_search(self.session_gen);
                    }
                    return QuickSwitchDelegatedAction::None;
                }
                wk_debug!(
                    trace_id,
                    "quickSwitch",
                    "dismissing QuickSwitch on focus loss (elapsed={}ms alt_held={} mouse_down={} search_mode={} fg=0x{:x} cls={} proc={}({}) {})",
                    elapsed,
                    alt_held,
                    mouse_down,
                    self.search_mode,
                    fg.0 as isize,
                    fg_cls,
                    fg_proc,
                    fg_pid,
                    hook_diag
                );
                self.close_and_release(trace_id);
                QuickSwitchDelegatedAction::Closed
            }
            SlintUiEvent::QsBoundsChanged {
                rect,
                list_width_ratio,
            } => {
                self.search_mode = true;
                self.sync_hook_search_flags();
                self.window_rect = *rect;
                self.list_width_ratio = clamp_finite_f32(*list_width_ratio, 0.20, 0.52);
                cfg.quick_switch.list_width_ratio = self.list_width_ratio;
                if cfg.quick_switch.remember_bounds {
                    self.persist_window_bounds(*rect, cfg, config_dir, trace_id);
                }
                QuickSwitchDelegatedAction::None
            }
            _ => QuickSwitchDelegatedAction::None,
        }
    }

    fn show_cmd_selected(
        &mut self,
        cmd: windows::Win32::UI::WindowsAndMessaging::SHOW_WINDOW_CMD,
        cfg: &WindowKitConfig,
    ) {
        let Some(entry) = self.filtered.get(self.selected_index).cloned() else {
            return;
        };
        if entry.is_tray_hidden || !entry.identity.verify_live(entry.info.hwnd) {
            return;
        }
        unsafe {
            let _ = ShowWindowAsync(entry.info.hwnd, cmd);
        }
        for e in &mut self.all_entries {
            if e.info.hwnd == entry.info.hwnd {
                if cmd == SW_MAXIMIZE {
                    e.info.is_maximized = true;
                    e.info.is_minimized = false;
                } else if cmd == SW_RESTORE {
                    e.info.is_maximized = false;
                    e.info.is_minimized = false;
                } else if cmd == SW_MINIMIZE {
                    e.info.is_minimized = true;
                }
            }
        }
        self.apply_filter(cfg);
        self.push_to_slint(cfg, false, true);
    }

    fn launch_new_instance_selected(&self, trace_id: &str) {
        let Some(entry) = self.filtered.get(self.selected_index) else {
            return;
        };
        if entry.info.exe_path.trim().is_empty() {
            return;
        }
        let ok = spawn_process_with_elevation_policy(&entry.info.exe_path, "", "", false);
        wk_info!(
            trace_id,
            "quickSwitch",
            "F9 launch new instance exe='{}' ok={}",
            entry.info.exe_path,
            ok
        );
    }

    fn execute_row_action_on_index(
        &mut self,
        idx: usize,
        kind: RowActionKind,
        cfg: &WindowKitConfig,
        trace_id: &str,
    ) {
        let Some(entry) = self.filtered.get(idx).cloned() else {
            return;
        };
        if entry.is_tray_hidden {
            return;
        }
        if kind == RowActionKind::Kill && !entry.identity.verify_live(entry.info.hwnd) {
            return;
        }
        match kind {
            RowActionKind::Minimize => minimize_window_async(entry.info.hwnd),
            RowActionKind::Close => close_window_async(entry.info.hwnd),
            RowActionKind::Kill => {
                let _ = kill_window_process_safe(entry.info.hwnd);
            }
        }
        if matches!(kind, RowActionKind::Close | RowActionKind::Kill) {
            self.all_entries.retain(|e| e.info.hwnd != entry.info.hwnd);
        } else {
            for e in &mut self.all_entries {
                if e.info.hwnd == entry.info.hwnd {
                    e.info.is_minimized = true;
                }
            }
            if !cfg.quick_switch.include_minimized {
                self.all_entries.retain(|e| e.info.hwnd != entry.info.hwnd);
            }
        }
        self.apply_filter(cfg);
        self.push_to_slint(cfg, false, true);
        wk_info!(
            trace_id,
            "quickSwitch",
            "executed row action {:?} on hwnd=0x{:x}",
            kind,
            entry.info.hwnd.0 as isize
        );
    }

    #[allow(clippy::too_many_arguments)]
    fn open_card(
        &mut self,
        via_alt_tab: bool,
        reverse: bool,
        scope: SwitchScope,
        defer_reveal: bool,
        tray_windows: &[(HWND, String)],
        cfg: &WindowKitConfig,
        trace_id: &str,
    ) {
        let open_t0 = Instant::now();
        let effective_fg_raw = self.resolve_effective_foreground_raw();
        if effective_fg_raw != 0 {
            update_mru_stack(&mut self.mru_history, effective_fg_raw);
        }

        let monitors = enumerate_monitors();
        self.monitors_snapshot = monitors.clone();
        let mut cursor = POINT::default();
        let _ = unsafe { GetCursorPos(&mut cursor) };
        let active_mon = monitor_for_point(cursor.x, cursor.y, &monitors)
            .or_else(|| monitors.first().cloned());
        self.active_mon_snapshot = active_mon.clone();

        let include_min = match scope {
            SwitchScope::SameApp => true,
            SwitchScope::GlobalAll => cfg.quick_switch.include_minimized,
        };
        let vd_filter = self.vd_filter.get_or_insert_with(VirtualDesktopFilter::new);
        vd_filter.reset_cached_current_guid();

        let enum_t0 = Instant::now();
        let mut raw_windows = enumerate_user_windows_with_vd_filter(
            include_min,
            &cfg.excluded_apps,
            Some(&monitors),
            Some(vd_filter),
        );
        let enum_ms = enum_t0.elapsed().as_millis();

        let vd_t0 = Instant::now();
        if cfg.quick_switch.current_desktop_only {
            raw_windows.retain(|w| vd_filter.is_on_current_desktop(w.hwnd));
        }
        let vd_ms = vd_t0.elapsed().as_millis();
        wk_debug!(
            trace_id,
            "quickSwitch",
            "[PERF] open_card prep: enum={}ms vd={}ms total={}ms count={}",
            enum_ms,
            vd_ms,
            open_t0.elapsed().as_millis(),
            raw_windows.len()
        );

        // 按事件驱动真 MRU 前景栈重排：当前前景恒居 0 位、上一真实活动窗恒居 1 位，彻底免疫 TopMost 置顶窗挤占！
        sort_entries_by_mru(&mut raw_windows, &self.mru_history, effective_fg_raw, |w| {
            w.hwnd.0 as isize
        });

        self.scope = scope;
        self.scope_app_label.clear();
        if scope == SwitchScope::SameApp {
            let fg = if effective_fg_raw != 0 {
                HWND(effective_fg_raw as *mut c_void)
            } else {
                unsafe { GetForegroundWindow() }
            };
            let (_, fg_proc, fg_exe) = get_window_process_info(fg);
            let target_proc = fg_proc.to_ascii_lowercase();
            let target_exe = fg_exe.to_ascii_lowercase();
            if target_proc.is_empty() && target_exe.is_empty() {
                input_coherence::set_quick_switch_flags(false, false);
                return;
            }
            self.scope_app_label = fg_proc;
            raw_windows.retain(|w| {
                (!target_exe.is_empty() && w.exe_path.to_ascii_lowercase() == target_exe)
                    || (!target_proc.is_empty()
                        && w.process_name.to_ascii_lowercase() == target_proc)
            });
            if raw_windows.len() < 2 {
                wk_debug!(
                    trace_id,
                    "quickSwitch",
                    "same-app switch skipped for '{}' (count={})",
                    self.scope_app_label,
                    raw_windows.len()
                );
                input_coherence::set_quick_switch_flags(false, false);
                return;
            }
        } else if !cfg.quick_switch.show_all_monitors
            && let Some(m) = &active_mon {
                raw_windows.retain(|w| {
                    w.monitor_id.eq_ignore_ascii_case(&m.id)
                        || (!m.device_name.is_empty()
                            && w.monitor_id.eq_ignore_ascii_case(&m.device_name))
                });
            }

        self.all_entries = raw_windows
            .into_iter()
            .map(|info| {
                let identity = ProcessIdentity::capture(info.pid);
                SwitchEntry {
                    info,
                    identity,
                    is_tray_hidden: false,
                    score: 0,
                }
            })
            .collect();

        if scope == SwitchScope::GlobalAll {
            for (thwnd, title) in tray_windows {
                if unsafe { !IsWindow(Some(*thwnd)).as_bool() } {
                    continue;
                }
                let (pid, proc_name, exe_path) = get_window_process_info(*thwnd);
                self.all_entries.push(SwitchEntry {
                    info: WindowInfo {
                        hwnd: *thwnd,
                        pid,
                        title: title.clone(),
                        class_name: String::new(),
                        process_name: proc_name,
                        exe_path,
                        rect: RectI::default(),
                        monitor_id: String::new(),
                        is_maximized: false,
                        is_minimized: true,
                    },
                    identity: ProcessIdentity::capture(pid),
                    is_tray_hidden: true,
                    score: 0,
                });
            }
        }

        self.icon_cache.clear();
        self.search_query.clear();
        self.search_mode = !via_alt_tab;
        self.opened_via_alt_tab = via_alt_tab;
        self.list_width_ratio = clamp_finite_f32(cfg.quick_switch.list_width_ratio, 0.20, 0.52);
        self.apply_filter(cfg);

        if via_alt_tab {
            let hwnds: Vec<isize> = self
                .filtered
                .iter()
                .map(|e| e.info.hwnd.0 as isize)
                .collect();
            self.selected_index =
                resolve_initial_alt_tab_index(&hwnds, effective_fg_raw, reverse);
        } else {
            self.selected_index = 0;
        }

        let now = Instant::now();
        self.session_gen = overlay_ui_host().begin_quick_switch_session();
        self.alt_up_watchdog_ticks = 0;
        self.open = true;
        self.opened_at = Some(now);
        self.last_hover_cursor = Some((cursor.x, cursor.y));
        self.last_keyboard_nav_at = Some(now);
        QUICK_SWITCH_IS_OPEN.store(true, Ordering::Release);

        if defer_reveal && via_alt_tab {
            // 120ms 延迟显窗轻量快切态：跳过 48 窗口图标解码与 Slint 大窗显隐，
            // 若用户轻点 Alt+Tab 松手即在 <5ms 内零闪烁切到目标窗口；按住超时或连按第 2 次 Tab 再瞬出完整面板。
            self.pending_reveal = true;
            self.sync_hook_search_flags();
            wk_debug!(
                trace_id,
                "quickSwitch",
                "entered PendingReveal scope={:?} items={} sel={}",
                scope,
                self.filtered.len(),
                self.selected_index
            );
            return;
        }

        self.pending_reveal = false;
        self.sync_hook_search_flags();
        self.populate_icons_and_show_panel(cfg, trace_id);
    }

    /// 延迟显窗定时器到期或用户连按第 2 记 Tab / 导航 / 入搜时，立即提取图标并呈现双栏预览面板
    pub fn reveal_pending_card(&mut self, cfg: &WindowKitConfig, trace_id: &str) -> bool {
        if !self.open || !self.pending_reveal {
            return false;
        }
        self.pending_reveal = false;
        self.sync_hook_search_flags();
        self.populate_icons_and_show_panel(cfg, trace_id);
        true
    }

    /// 消费后台非阻塞高清图标线程回填的增量批次：写入跨会话缓存，并在面板可见时平滑原地刷新。
    pub fn drain_async_icon_updates(&mut self, cfg: &WindowKitConfig) {
        let pending = match self.async_icon_results.lock() {
            Ok(mut q) if !q.is_empty() => std::mem::take(&mut *q),
            _ => return,
        };
        let mut updated_visible = false;
        for item in pending {
            if item.icon_px == self.persistent_icons.icon_px
                && item.dark_theme == self.persistent_icons.dark_theme
            {
                self.persistent_icons.put(
                    item.hwnd_raw,
                    item.pid,
                    item.shared_key.as_deref(),
                    item.rgba.clone(),
                );
            }
            if self.open
                && !self.pending_reveal
                && item.session_gen == self.session_gen
                && self
                    .all_entries
                    .iter()
                    .any(|e| e.info.hwnd.0 as isize == item.hwnd_raw)
            {
                self.icon_cache.insert(item.hwnd_raw, item.rgba);
                updated_visible = true;
            }
        }
        if updated_visible {
            self.push_to_slint(cfg, false, true);
        }
    }

    fn populate_icons_and_show_panel(&mut self, cfg: &WindowKitConfig, trace_id: &str) {
        let reveal_t0 = Instant::now();
        let active_mon = self
            .active_mon_snapshot
            .clone()
            .or_else(|| self.monitors_snapshot.first().cloned());
        let work = active_mon
            .as_ref()
            .map(|m| m.work_rect)
            .unwrap_or(RectI::new(0, 0, 1920, 1040));
        let dpi = active_mon.as_ref().map(|m| m.dpi).unwrap_or(96).max(96);
        let user_scale = active_mon
            .as_ref()
            .map(|m| cfg.user_ui_scale_multiplier(m))
            .unwrap_or(1.0);
        self.card_dpi = dpi;
        let icon_px = compute_icon_target_px_for_dpi(
            ((dpi as f32 * user_scale).round() as u32).max(96),
        );
        let dark_theme = cfg.is_dark_theme();

        // 零阻塞首帧图标解析策略（对标世界级原生切窗器）：
        // 1. 优先 0ms 命中跨会话两级 LRU 缓存（按 (hwnd, pid) 精准保留多用户浏览器图标，按 exe 共享新窗）；
        // 2. 未命中窗口在首帧仅走纯内核零阻塞 GCLP_HICON 快路径（0 次 SendMessageTimeout / 0 次 COM / 0 次 Worker）；
        // 3. 所有需 WM_GETICON / AppxManifest / AppsFolder Worker 提取的高清图标统一异步回填并原地热刷新。
        self.persistent_icons.sync_context(icon_px, dark_theme);
        self.icon_cache.clear();
        let mut cache_hits = 0usize;
        let mut missing_jobs: Vec<AsyncIconJob> = Vec::new();
        for entry in self.all_entries.iter().take(48) {
            let hwnd_raw = entry.info.hwnd.0 as isize;
            let pid = entry.info.pid;
            let is_uwp = is_uwp_frame_class(&entry.info.class_name);
            if let Some(cached) = self.persistent_icons.get_exact(hwnd_raw, pid) {
                self.icon_cache.insert(hwnd_raw, cached);
                cache_hits += 1;
                continue;
            }
            let exe_key = if !is_uwp && !entry.info.exe_path.trim().is_empty() {
                entry.info.exe_path.trim().to_ascii_lowercase()
            } else {
                String::new()
            };
            if !exe_key.is_empty()
                && let Some(shared) = self.persistent_icons.get_shared(&exe_key)
            {
                self.icon_cache.insert(hwnd_raw, shared);
                cache_hits += 1;
                // 仍然低成本在后台核验一次该窗口是否自带独立动态图标（如 Chrome 多用户角标），绝不卡首帧
                missing_jobs.push(AsyncIconJob {
                    hwnd_raw,
                    pid,
                    exe_path: entry.info.exe_path.clone(),
                    class_name: entry.info.class_name.clone(),
                });
                continue;
            }
            if !is_uwp
                && let Some(fast_rgba) =
                    extract_window_icon_fast_nonblocking_rgba8(entry.info.hwnd, icon_px, false)
            {
                self.icon_cache.insert(hwnd_raw, fast_rgba);
            }
            missing_jobs.push(AsyncIconJob {
                hwnd_raw,
                pid,
                exe_path: entry.info.exe_path.clone(),
                class_name: entry.info.class_name.clone(),
            });
        }
        let icon_sync_ms = reveal_t0.elapsed().as_millis();
        let miss_count = missing_jobs.len();

        let my_gen = self.session_gen;
        self.async_icon_latest_gen.store(my_gen, Ordering::Release);
        if !missing_jobs.is_empty() {
            let results_q = Arc::clone(&self.async_icon_results);
            let latest_gen = Arc::clone(&self.async_icon_latest_gen);
            let notify_hwnd_raw = self.control_hwnd.0 as isize;
            let _ = std::thread::Builder::new()
                .name("t3k-qs-icons".to_string())
                .spawn(move || {
                    let mut packaged_reuse: HashMap<String, CachedRgbaIcon> = HashMap::new();
                    let mut batch: Vec<AsyncIconResult> = Vec::with_capacity(8);
                    let flush_batch = |pending: &mut Vec<AsyncIconResult>| {
                        if pending.is_empty() {
                            return;
                        }
                        if let Ok(mut q) = results_q.lock() {
                            q.append(pending);
                        } else {
                            pending.clear();
                        }
                        if notify_hwnd_raw != 0 {
                            unsafe {
                                let _ = PostMessageW(
                                    Some(HWND(notify_hwnd_raw as *mut c_void)),
                                    WM_WK_INTERNAL_SLINT_EVENT,
                                    WPARAM(0),
                                    LPARAM(0),
                                );
                            }
                        }
                    };
                    for job in missing_jobs {
                        if latest_gen.load(Ordering::Acquire) != my_gen {
                            break;
                        }
                        let hwnd = HWND(job.hwnd_raw as *mut c_void);
                        if !unsafe { IsWindow(Some(hwnd)).as_bool() } {
                            continue;
                        }
                        let is_uwp = is_uwp_frame_class(&job.class_name);
                        let aumid = if is_uwp {
                            get_window_aumid(hwnd).unwrap_or_default()
                        } else {
                            String::new()
                        };
                        let shared_key = if is_uwp && !aumid.is_empty() {
                            Some(format!("aumid:{}", aumid.to_ascii_lowercase()))
                        } else if !is_uwp && !job.exe_path.trim().is_empty() {
                            Some(job.exe_path.trim().to_ascii_lowercase())
                        } else {
                            None
                        };
                        let rgba_opt = if is_uwp && !aumid.is_empty() {
                            let rk = aumid.to_ascii_lowercase();
                            if let Some(hit) = packaged_reuse.get(&rk) {
                                Some(hit.clone())
                            } else {
                                let ext = extract_window_icon_rgba8_themed(
                                    hwnd,
                                    &job.exe_path,
                                    &aumid,
                                    icon_px,
                                    dark_theme,
                                );
                                if let Some(ref ok_rgba) = ext {
                                    packaged_reuse.insert(rk, ok_rgba.clone());
                                }
                                ext
                            }
                        } else {
                            extract_window_icon_rgba8_themed(
                                hwnd,
                                &job.exe_path,
                                &aumid,
                                icon_px,
                                dark_theme,
                            )
                        };
                        if let Some(rgba) = rgba_opt {
                            batch.push(AsyncIconResult {
                                session_gen: my_gen,
                                icon_px,
                                dark_theme,
                                hwnd_raw: job.hwnd_raw,
                                pid: job.pid,
                                shared_key,
                                rgba,
                            });
                            if batch.len() >= 6 {
                                flush_batch(&mut batch);
                            }
                        }
                    }
                    flush_batch(&mut batch);
                });
        }

        let scale = active_mon
            .as_ref()
            .map(|m| cfg.effective_ui_scale(m))
            .unwrap_or_else(|| (dpi as f32 / 96.0).max(1.0));

        // 5/8 × 5/8 黄金比例视野（1:1 对标 AltTabio），记住拖缩后跨屏安全恢复
        let default_w = ((work.width() as f32) * (5.0 / 8.0)).round() as i32;
        let default_h = ((work.height() as f32) * (5.0 / 8.0)).round() as i32;
        let desired_w = if cfg.quick_switch.remember_bounds {
            cfg.quick_switch
                .custom_width_dip
                .map(|w| (w * scale).round() as i32)
                .unwrap_or(default_w)
        } else {
            default_w
        };
        let desired_h = if cfg.quick_switch.remember_bounds {
            cfg.quick_switch
                .custom_height_dip
                .map(|h| (h * scale).round() as i32)
                .unwrap_or(default_h)
        } else {
            default_h
        };
        let min_w = (MIN_WIN_W_DIP * scale).round() as i32;
        let min_h = (MIN_WIN_H_DIP * scale).round() as i32;

        let target_rect =
            if cfg.quick_switch.remember_bounds && cfg.quick_switch.custom_rel_rect.is_some() {
                ensure_window_rect_on_live_monitors(
                    &cfg.quick_switch.custom_monitor_id,
                    cfg.quick_switch.custom_rel_rect,
                    desired_w.max(min_w),
                    desired_h.max(min_h),
                    active_mon.as_ref(),
                    &self.monitors_snapshot,
                )
            } else {
                let min_cw = min_w.min(work.width().max(1));
                let min_ch = min_h.min(work.height().max(1));
                let max_cw = (work.width() - 32).max(min_cw);
                let max_ch = (work.height() - 32).max(min_ch);
                let cw = clamp_i32_safe(desired_w, min_cw, max_cw);
                let ch = clamp_i32_safe(desired_h, min_ch, max_ch);
                RectI::from_xywh(
                    work.left + (work.width() - cw) / 2,
                    work.top + (work.height() - ch) / 2,
                    cw,
                    ch,
                )
            };

        let mut cursor = POINT::default();
        let _ = unsafe { GetCursorPos(&mut cursor) };
        let now = Instant::now();
        self.window_rect = target_rect;
        self.opened_at = Some(now);
        self.last_hover_cursor = Some((cursor.x, cursor.y));
        self.last_keyboard_nav_at = Some(now);

        self.push_to_slint(cfg, true, true);

        wk_info!(
            trace_id,
            "quickSwitch",
            "[PERF] opened QuickSwitch scope={:?} items={} size={}x{} dpi={} icon_sync={}ms reveal_total={}ms cache_hit={} async_backfill={}",
            self.scope,
            self.filtered.len(),
            self.window_rect.width(),
            self.window_rect.height(),
            self.card_dpi,
            icon_sync_ms,
            reveal_t0.elapsed().as_millis(),
            cache_hits,
            miss_count
        );
    }

    fn push_to_slint(&self, cfg: &WindowKitConfig, reposition_window: bool, items_changed: bool) {
        let lang = cfg.resolved_language();
        let mut rows = if items_changed {
            Vec::with_capacity(self.filtered.len())
        } else {
            Vec::new()
        };
        if items_changed {
            for (idx, entry) in self.filtered.iter().enumerate() {
                let hwnd_raw = entry.info.hwnd.0 as isize;
                let is_pinned = if !entry.is_tray_hidden {
                    let ex = unsafe { GetWindowLongPtrW(entry.info.hwnd, GWL_EXSTYLE) as u32 };
                    (ex & WS_EX_TOPMOST.0) != 0
                } else {
                    false
                };
                let state_badge = if entry.is_tray_hidden {
                    lang.text(UiKey::QsBadgeTray).to_string()
                } else if is_pinned {
                    lang.text(UiKey::QsBadgePin).to_string()
                } else if entry.info.is_minimized {
                    lang.text(UiKey::QsBadgeMin).to_string()
                } else {
                    String::new()
                };
                rows.push(QuickSwitchRowData {
                    index: idx as i32,
                    title: entry.info.title.clone(),
                    app_name: entry.info.process_name.clone(),
                    icon_rgba: self.icon_cache.get(&hwnd_raw).cloned(),
                    number_label: if idx < 9 {
                        (idx + 1).to_string()
                    } else {
                        String::new()
                    },
                    is_minimized: entry.info.is_minimized,
                    is_pinned,
                    is_tray: entry.is_tray_hidden,
                    state_badge,
                });
            }
        }

        let (selected_title, selected_app_name, selected_icon_rgba, selected_is_pinned) =
            if let Some(sel) = self.filtered.get(self.selected_index) {
                let hwnd_raw = sel.info.hwnd.0 as isize;
                let pinned = if !sel.is_tray_hidden {
                    let ex = unsafe { GetWindowLongPtrW(sel.info.hwnd, GWL_EXSTYLE) as u32 };
                    (ex & WS_EX_TOPMOST.0) != 0
                } else {
                    false
                };
                (
                    sel.info.title.clone(),
                    sel.info.process_name.clone(),
                    self.icon_cache.get(&hwnd_raw).cloned(),
                    pinned,
                )
            } else {
                (String::new(), String::new(), None, false)
            };

        let (preview_target_hwnd, preview_target_minimized, preview_target_norm_rect) =
            if let Some(sel) = self.filtered.get(self.selected_index) {
                if sel.is_tray_hidden {
                    (0, true, None)
                } else {
                    let normal_rect = if sel.info.is_minimized {
                        get_window_normal_placement_rect(sel.info.hwnd)
                    } else {
                        None
                    };
                    let fallback_mon = monitor_for_hwnd(sel.info.hwnd, &self.monitors_snapshot);
                    let norm = resolve_quick_switch_preview_norm_rect(
                        sel.info.rect,
                        normal_rect,
                        sel.info.is_minimized,
                        &self.monitors_snapshot,
                        fallback_mon.as_ref(),
                    );
                    (sel.info.hwnd.0 as isize, sel.info.is_minimized, norm)
                }
            } else {
                (0, true, None)
            };

        let ui_scale = self
            .active_mon_snapshot
            .as_ref()
            .map(|m| cfg.user_ui_scale_multiplier(m))
            .unwrap_or(1.0);

        let _ = overlay_ui_host().show_or_update_quick_switch(QuickSwitchViewState {
            session_gen: self.session_gen,
            theme: SlintThemeSpec {
                dark: cfg.is_dark_theme(),
                accent_hex: cfg.accent_color.clone(),
                lang,
                ui_scale,
            },
            window_rect: self.window_rect,
            items: rows,
            items_changed,
            selected_index: self.selected_index as i32,
            selected_title,
            selected_app_name,
            selected_icon_rgba,
            selected_is_pinned,
            allow_pin_action: crate::features::always_on_top::should_allow_topmost_toggle(
                cfg.features.always_on_top,
                selected_is_pinned,
            ),
            filter_text: self.search_query.clone(),
            search_visible: true,
            search_locked: self.search_mode,
            show_numbers: cfg.quick_switch.show_numbers,
            show_app_names: cfg.quick_switch.show_app_names || cfg.quick_switch.show_process_badge,
            compact_list: cfg.quick_switch.compact_density,
            same_app_mode: self.scope == SwitchScope::SameApp,
            scope_title: self.scope_app_label.clone(),
            list_width_ratio: self.list_width_ratio,
            show_live_preview: cfg.quick_switch.show_live_preview,
            preview_in_desktop_position: self.effective_desktop_preview(cfg),
            preview_target_hwnd,
            preview_target_minimized,
            preview_target_norm_rect,
            reposition_window,
        });
    }

    fn persist_window_bounds(
        &mut self,
        rect: RectI,
        cfg: &mut WindowKitConfig,
        config_dir: &Path,
        trace_id: &str,
    ) {
        let monitors = enumerate_monitors();
        let cx = (rect.left + rect.right) / 2;
        let cy = (rect.top + rect.bottom) / 2;
        let Some(mon) = monitor_for_point(cx, cy, &monitors).or_else(|| monitors.first().cloned())
        else {
            return;
        };
        let scale = cfg.effective_ui_scale(&mon);
        cfg.quick_switch.custom_width_dip = Some((rect.width() as f32 / scale).round());
        cfg.quick_switch.custom_height_dip = Some((rect.height() as f32 / scale).round());
        cfg.quick_switch.custom_monitor_id = mon.id.clone();
        cfg.quick_switch.custom_rel_rect =
            NormalizedWorkRect::from_rect_in_work_area(rect, mon.work_rect);
        cfg.quick_switch.list_width_ratio = self.list_width_ratio;
        self.write_bounds_payload_and_notify(cfg, config_dir, trace_id);
    }

    fn write_bounds_payload_and_notify(
        &self,
        cfg: &WindowKitConfig,
        config_dir: &Path,
        trace_id: &str,
    ) {
        let mut root = JsonValue::object();
        if let Some(w) = cfg.quick_switch.custom_width_dip {
            root.insert("customWidthDip", JsonValue::Number(w as f64));
        }
        if let Some(h) = cfg.quick_switch.custom_height_dip {
            root.insert("customHeightDip", JsonValue::Number(h as f64));
        }
        root.insert(
            "listWidthRatio",
            JsonValue::Number(((cfg.quick_switch.list_width_ratio as f64) * 1000.0).round() / 1000.0),
        );
        root.insert(
            "customMonitorId",
            JsonValue::String(cfg.quick_switch.custom_monitor_id.clone()),
        );
        if let Some(rel) = cfg.quick_switch.custom_rel_rect {
            root.insert("customRelRect", rel.to_json());
        }
        let ipc_ok = crate::pal::emit_host_event("quickSwitchBounds", &root.to_string_compact());
        let out_path = config_dir.join(FILE_QUICKSWITCH_BOUNDS_RESULT);
        if !ipc_ok && write_text_file_atomic(&out_path, &root.to_string_pretty()).is_ok() {
            let cls = to_wide(HOST_MESSAGE_WINDOW_CLASS);
            if let Ok(host_hwnd) = unsafe { FindWindowW(PCWSTR(cls.as_ptr()), PCWSTR::null()) }
                && !host_hwnd.0.is_null() {
                    let msg_id = host_bounds_msg_id();
                    if msg_id != 0 {
                        unsafe {
                            let _ = PostMessageW(Some(host_hwnd), msg_id, WPARAM(1), LPARAM(0));
                        }
                    }
                }
            wk_debug!(
                trace_id,
                "quickSwitch",
                "persisted custom bounds -> {}",
                out_path.display()
            );
        }
    }

    fn commit_selected_and_close(&mut self, trace_id: &str) -> QuickSwitchDelegatedAction {
        let target = self.filtered.get(self.selected_index).cloned();
        let was_pending = self.pending_reveal;

        if let Some(entry) = target {
            if entry.is_tray_hidden {
                let raw = entry.info.hwnd.0 as isize;
                self.record_committed_target(raw);
                self.close_and_release(trace_id);
                return QuickSwitchDelegatedAction::RestoreTrayWindowAndClose(raw);
            }
            let target_raw = entry.info.hwnd.0 as isize;
            let proc_name = entry.info.process_name.clone();
            let closing_gen = self.session_gen;
            self.record_committed_target(target_raw);
            self.clear_session_state();
            if was_pending {
                // 延迟显窗期直通快切 (<5ms)：未弹 Slint 窗、未抽图标，直接零闪烁切换目标窗口！
                let ok = activate_window_or_popup(HWND(target_raw as *mut c_void));
                wk_info!(
                    trace_id,
                    "quickSwitch",
                    "committed zero-flicker fast switch to hwnd=0x{:x} proc={} ok={}",
                    target_raw,
                    proc_name,
                    ok
                );
                return QuickSwitchDelegatedAction::Closed;
            }
            // 委托持有前台权的 Slint UI 线程原子化完成「退 TOPMOST -> UWP 双层激活 -> 隐藏 -> 防回弹校验」
            overlay_ui_host().hide_quick_switch_and_activate(target_raw, closing_gen);
            wk_info!(
                trace_id,
                "quickSwitch",
                "committed switch to hwnd=0x{:x} proc={} (atomic UI-thread handoff)",
                target_raw,
                proc_name
            );
            return QuickSwitchDelegatedAction::Closed;
        }
        self.close_and_release(trace_id);
        QuickSwitchDelegatedAction::Closed
    }

    fn clear_session_state(&mut self) {
        overlay_ui_host().invalidate_quick_switch_session(self.session_gen);
        self.async_icon_latest_gen.store(0, Ordering::Release);
        self.session_gen = 0;
        self.alt_up_watchdog_ticks = 0;
        self.icon_cache.clear();
        self.all_entries.clear();
        self.filtered.clear();
        self.search_query.clear();
        self.search_mode = false;
        self.open = false;
        self.pending_reveal = false;
        self.last_keyboard_nav_at = None;
        self.last_hover_cursor = None;
        QUICK_SWITCH_IS_OPEN.store(false, Ordering::Release);
        QUICK_SWITCH_SEARCH_LOCKED.store(false, Ordering::Release);
        QUICK_SWITCH_HAS_QUERY.store(false, Ordering::Release);
        input_coherence::set_quick_switch_flags(false, false);
    }

    pub fn close_and_release(&mut self, trace_id: &str) {
        let was_visible = self.is_visible();
        let closing_gen = self.session_gen;
        self.clear_session_state();
        if was_visible {
            overlay_ui_host().hide_quick_switch(closing_gen);
        }
        wk_debug!(
            trace_id,
            "quickSwitch",
            "closed Slint QuickSwitch (was_visible={}) and released icon cache",
            was_visible
        );
    }

    pub fn destroy(&mut self) {
        self.close_and_release("destroy");
    }

    fn apply_filter(&mut self, cfg: &WindowKitConfig) {
        let mut matched: Vec<SwitchEntry> = Vec::new();
        for e in &self.all_entries {
            if let Some(score) = score_window_match(
                &self.search_query,
                &e.info.title,
                &e.info.process_name,
                cfg.quick_switch.enable_pinyin_search,
            ) {
                let mut cloned = e.clone();
                cloned.score = score;
                matched.push(cloned);
            }
        }
        if !self.search_query.trim().is_empty() {
            matched.sort_by_key(|a| std::cmp::Reverse(a.score));
        }
        self.filtered = matched;
        if self.filtered.is_empty() {
            self.selected_index = 0;
        } else {
            self.selected_index = self.selected_index.min(self.filtered.len() - 1);
        }
    }

    fn step_selection_data_only(&mut self, delta: i32) {
        if self.filtered.is_empty() {
            return;
        }
        let len = self.filtered.len() as i32;
        self.selected_index = ((self.selected_index as i32 + delta).rem_euclid(len)) as usize;
        self.mark_keyboard_navigation();
    }

    fn step_selection(&mut self, delta: i32, cfg: &WindowKitConfig) {
        if self.filtered.is_empty() {
            return;
        }
        self.step_selection_data_only(delta);
        self.push_to_slint(cfg, false, false);
    }
}

impl Drop for QuickSwitchManager {
    fn drop(&mut self) {
        self.destroy();
    }
}
