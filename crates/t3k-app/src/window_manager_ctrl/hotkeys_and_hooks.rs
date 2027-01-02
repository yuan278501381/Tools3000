//! 窗口管理 (WindowKit) 14 项全局热键 + 0..9 布局数字热键同步与 P1 零阻塞输入仲裁桥接。
//!
//! 严格遵循架构红线：
//! - **Rule-R8**：P3 `Tools3000_Overlay.exe` 零 `WH_KEYBOARD_LL` / `WH_MOUSE_LL` 钩子；所有低级键鼠拦截
//!   全部收敛至 P1 `InputArbitrator` 的 `KeyboardSlotKind::ContextPriority` 与 `MouseSlotKind::PreIntercept`；
//! - **零热路径开销**：窗口管理未开启时单次 `AtomicU32::load(Relaxed)` 即返回 `false`（`< 2ns`），
//!   0 堆分配、0 文件 I/O、0 阻塞等待；
//! - **1:1 复刻原正式版 `9eec225`**：支持 14 项具名热键、0..9 布局数字热键 (`Ctrl+Alt+Win+0..9`)、
//!   Quick Switch (`Alt+Tab` / 同应用 `Alt+\`` / 键盘导航 / 外点关闭)、Alt+拖拽/缩放、
//!   Alt/标题栏滚轮改透明度、拖拽中右键切吸附与滚轮循环切布局。

use std::collections::{BTreeMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU32, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::thread;

use serde_json::{Value, json};
use t3k_hooks::arbitrator::{KeyboardSlotKind, MouseSlotKind, input_context_bits};
use t3k_hooks::constants::{
    APP_MOD_MASK_ALT, APP_MOD_MASK_CTRL, APP_MOD_MASK_SHIFT, APP_MOD_MASK_WIN,
    TAG_INTERNAL_KB, TAG_INTERNAL_MOUSE, TAG_REMAPPER_OUTPUT, VK_CONTROL, VK_LCONTROL, VK_LMENU,
    VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT,
};
use t3k_hooks::keyboard_hook::{HookHotkeyCallback, suppress_alt_menu_activation};
use t3k_hooks::{HotkeyDef, ModKey};
use t3k_ipc::{HostEnvelope, OutboundPriority};
use t3k_logging::t3k_info;

use crate::input_exec::monotonic_ms;
use crate::managed_registry::ResidentRole;
use crate::runtime_wiring::P1RuntimeCoordinator;

use super::hook_state::{
    AsyncModSnapshot, HookQsDecision, PHYS_MOD_LALT, PHYS_MOD_RALT, PhysModTracker,
    SAME_APP_MOD_ALT, SAME_APP_MOD_CTRL, SAME_APP_MOD_SHIFT, SAME_APP_MOD_WIN,
    evaluate_quick_switch_hook_step, is_japanese_ime_hankaku_conflict,
    is_point_in_local_titlebar_band, is_system_shell_desktop_class,
    is_tools3000_interactive_overlay_class, is_windows_native_task_switcher_class,
    reconcile_native_alt_tab_session_before_dispatch, resolve_effective_mods,
    should_emit_alt_drag_move, should_intercept_snap_wheel,
    should_reset_native_alt_tab_session_on_alt_up, should_send_alt_menu_suppress_mask,
    should_send_alt_up_fallback_mask, should_trigger_alt_release_commit,
};
use super::schema::{WINDOW_MANAGER_HOTKEY_SPECS, has_any_active_feature, load_normalized_wm_state};

// ── 1. 原子特性标志位图（热路径 <2ns 读取）──────────────────────────────────

const WM_FLAG_MASTER_ENABLED: u32 = 1 << 0;
const WM_FLAG_QS_ALT_TAB: u32 = 1 << 1;
const WM_FLAG_QS_SAME_APP: u32 = 1 << 2;
const WM_FLAG_ALT_DRAG: u32 = 1 << 3;
const WM_FLAG_ALT_DRAG_CTRL: u32 = 1 << 4;
const WM_FLAG_OPACITY_WHEEL: u32 = 1 << 5;
const WM_FLAG_SNAP_RIGHT_CLICK: u32 = 1 << 6;
const WM_FLAG_SNAP_WHEEL_CYCLE: u32 = 1 << 7;
const WM_FLAG_SNAP_ZONES_ENABLED: u32 = 1 << 8;

/// P1 乐观置位 `qs_open=true` 后，若迟迟未收到 P3 权威确认且已无活跃 Alt 会话/搜索锁定的自愈上限（毫秒）。
const QS_OPTIMISTIC_UNCONFIRMED_TIMEOUT_MS: u32 = 1_500;

/// P1 <-> P3 共享的窗口管理热路径原子快照（零锁查询 + 极低成本动态更新）。
pub struct WindowManagerLiveState {
    flags: AtomicU32,
    same_app_vk: AtomicU32,
    same_app_mods: AtomicU32,
    qs_open: AtomicBool,
    qs_optimistic_since_ms: AtomicU32,
    qs_search_locked: AtomicBool,
    qs_has_query: AtomicBool,
    qs_alt_session: AtomicBool,
    qs_same_app_session: AtomicBool,
    snap_overlay_visible: AtomicBool,
    snap_dragging: AtomicBool,
    has_multiple_snap_layouts: AtomicBool,
    snap_right_click_swallow_up: AtomicBool,
    alt_drag_active: AtomicBool,
    alt_drag_is_resize: AtomicBool,
    alt_drag_has_sent_move: AtomicBool,
    last_alt_drag_move_ms: AtomicU32,
    last_alt_drag_x: AtomicI32,
    last_alt_drag_y: AtomicI32,
    last_alt_drag_sent_x: AtomicI32,
    last_alt_drag_sent_y: AtomicI32,
    pinned_count: AtomicU32,
    tray_minimized_count: AtomicU32,
    phys_tracker: Mutex<PhysModTracker>,
    alt_drag_excluded: RwLock<HashSet<String>>,
    registered_hotkeys: Mutex<BTreeMap<String, String>>,
}

impl WindowManagerLiveState {
    fn new() -> Self {
        Self {
            flags: AtomicU32::new(0),
            same_app_vk: AtomicU32::new(0xC0), // VK_OEM_3 ('`')
            same_app_mods: AtomicU32::new(APP_MOD_MASK_ALT as u32),
            qs_open: AtomicBool::new(false),
            qs_optimistic_since_ms: AtomicU32::new(0),
            qs_search_locked: AtomicBool::new(false),
            qs_has_query: AtomicBool::new(false),
            qs_alt_session: AtomicBool::new(false),
            qs_same_app_session: AtomicBool::new(false),
            snap_overlay_visible: AtomicBool::new(false),
            snap_dragging: AtomicBool::new(false),
            has_multiple_snap_layouts: AtomicBool::new(true),
            snap_right_click_swallow_up: AtomicBool::new(false),
            alt_drag_active: AtomicBool::new(false),
            alt_drag_is_resize: AtomicBool::new(false),
            alt_drag_has_sent_move: AtomicBool::new(false),
            last_alt_drag_move_ms: AtomicU32::new(0),
            last_alt_drag_x: AtomicI32::new(0),
            last_alt_drag_y: AtomicI32::new(0),
            last_alt_drag_sent_x: AtomicI32::new(0),
            last_alt_drag_sent_y: AtomicI32::new(0),
            pinned_count: AtomicU32::new(0),
            tray_minimized_count: AtomicU32::new(0),
            phys_tracker: Mutex::new(PhysModTracker::default()),
            alt_drag_excluded: RwLock::new(HashSet::new()),
            registered_hotkeys: Mutex::new(BTreeMap::new()),
        }
    }

    pub fn global() -> &'static Self {
        static INST: OnceLock<WindowManagerLiveState> = OnceLock::new();
        INST.get_or_init(Self::new)
    }

    /// 根据归一化后的 `(enabled, settings)` 无锁刷新热路径位图与排除名单。
    pub fn refresh_from_settings(&self, enabled: bool, settings: &Value) {
        let mut bits = 0u32;
        if enabled {
            bits |= WM_FLAG_MASTER_ENABLED;
            let f = settings.get("features");
            let feat = |k: &str| {
                f.and_then(|o| o.get(k))
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
            };
            if feat("quickSwitch") {
                if settings
                    .pointer("/quickSwitch/replaceAltTab")
                    .and_then(Value::as_bool)
                    .unwrap_or(true)
                {
                    bits |= WM_FLAG_QS_ALT_TAB;
                }
                if settings
                    .pointer("/quickSwitch/sameAppEnabled")
                    .and_then(Value::as_bool)
                    .unwrap_or(false)
                {
                    let raw_hk = settings
                        .pointer("/quickSwitch/sameAppHotkey")
                        .and_then(Value::as_str)
                        .unwrap_or("Alt+`");
                    if let Some((mods, vk)) = parse_same_app_hotkey_spec(raw_hk) {
                        self.same_app_mods.store(mods as u32, Ordering::Release);
                        self.same_app_vk.store(vk, Ordering::Release);
                        bits |= WM_FLAG_QS_SAME_APP;
                    }
                }
            }
            if feat("altDrag") {
                bits |= WM_FLAG_ALT_DRAG;
                let modifier = settings
                    .pointer("/altDrag/modifier")
                    .and_then(Value::as_str)
                    .unwrap_or("alt");
                if modifier.eq_ignore_ascii_case("ctrl_alt")
                    || modifier.eq_ignore_ascii_case("ctrl+alt")
                {
                    bits |= WM_FLAG_ALT_DRAG_CTRL;
                }
            }
            if feat("opacity")
                && settings
                    .pointer("/opacity/wheelOnTitlebar")
                    .or_else(|| settings.pointer("/opacity/altWheelEnabled"))
                    .and_then(Value::as_bool)
                    .unwrap_or(true)
            {
                bits |= WM_FLAG_OPACITY_WHEEL;
            }
            if feat("snapZones") {
                bits |= WM_FLAG_SNAP_ZONES_ENABLED;
                let mode = settings
                    .pointer("/snapZones/triggerMode")
                    .and_then(Value::as_str)
                    .unwrap_or("shift");
                if mode.eq_ignore_ascii_case("right_click")
                    || mode.eq_ignore_ascii_case("rightclick")
                {
                    bits |= WM_FLAG_SNAP_RIGHT_CLICK;
                }
                if settings
                    .pointer("/snapZones/scrollWheelSwitchLayout")
                    .and_then(Value::as_bool)
                    .unwrap_or(true)
                {
                    bits |= WM_FLAG_SNAP_WHEEL_CYCLE;
                }
            }
        }
        self.flags.store(bits, Ordering::Release);

        if let Some(arr) = settings
            .pointer("/snapZones/layouts")
            .and_then(Value::as_array)
        {
            let non_empty = arr
                .iter()
                .filter(|l| {
                    l.get("type")
                        .and_then(Value::as_str)
                        .map(|t| !t.eq_ignore_ascii_case("none"))
                        .unwrap_or(true)
                })
                .count();
            self.has_multiple_snap_layouts
                .store(non_empty > 1, Ordering::Release);
        }

        let mut excl = HashSet::new();
        if let Some(arr) = settings
            .pointer("/altDrag/excludedApps")
            .and_then(Value::as_array)
        {
            for item in arr {
                if let Some(s) = item.as_str() {
                    let norm = s.trim().to_ascii_lowercase();
                    if !norm.is_empty() {
                        excl.insert(norm);
                    }
                }
            }
        }
        if let Ok(mut guard) = self.alt_drag_excluded.write() {
            *guard = excl;
        }
    }

    /// 更新来自 P3 `windowManager.runtimeState` 事件的实时运行态（供热路径钩子与统计共用）。
    pub fn apply_overlay_runtime_state(
        &self,
        payload: &Value,
        arbitrator: &t3k_hooks::InputArbitrator,
    ) {
        if let Some(open) = payload.get("qsOpen").and_then(Value::as_bool) {
            self.qs_open.store(open, Ordering::Release);
            // 已收到 P3 权威回传，清零未确认乐观时间戳
            self.qs_optimistic_since_ms.store(0, Ordering::Release);
            arbitrator.set_context_bit(input_context_bits::QUICK_SWITCH_ACTIVE, open);
            if !open {
                self.qs_alt_session.store(false, Ordering::Release);
                self.qs_same_app_session.store(false, Ordering::Release);
                self.qs_search_locked.store(false, Ordering::Release);
                self.qs_has_query.store(false, Ordering::Release);
                arbitrator.set_context_bit(input_context_bits::QUICK_SWITCH_SEARCH_LOCKED, false);
                if let Ok(mut tr) = self.phys_tracker.try_lock() {
                    tr.qs_alt_session_start_ms = 0;
                    tr.alt_menu_mask_sent = false;
                }
            }
        }
        if let Some(locked) = payload.get("qsSearchLocked").and_then(Value::as_bool) {
            self.qs_search_locked.store(locked, Ordering::Release);
            arbitrator.set_context_bit(input_context_bits::QUICK_SWITCH_SEARCH_LOCKED, locked);
        }
        if let Some(has_q) = payload.get("qsHasQuery").and_then(Value::as_bool) {
            self.qs_has_query.store(has_q, Ordering::Release);
        }
        if let Some(snap_vis) = payload.get("snapOverlayVisible").and_then(Value::as_bool) {
            self.snap_overlay_visible
                .store(snap_vis, Ordering::Release);
        }
        if let Some(snap_drag) = payload.get("snapDragging").and_then(Value::as_bool) {
            self.snap_dragging.store(snap_drag, Ordering::Release);
            if !snap_drag {
                self.snap_right_click_swallow_up
                    .store(false, Ordering::Release);
            }
        }
        if let Some(multi) = payload
            .get("hasMultipleSnapLayouts")
            .and_then(Value::as_bool)
        {
            self.has_multiple_snap_layouts
                .store(multi, Ordering::Release);
        }
        if let Some(pinned) = payload.get("pinnedCount").and_then(Value::as_u64) {
            self.pinned_count.store(pinned as u32, Ordering::Release);
        }
        if let Some(tray) = payload.get("trayMinimizedCount").and_then(Value::as_u64) {
            self.tray_minimized_count
                .store(tray as u32, Ordering::Release);
        }
    }

    /// P1 在转发 `inputAltTab` 时乐观置位 `qs_open=true`，同时记录未确认起始时间戳以便异常失联时自动自愈。
    pub(crate) fn mark_qs_optimistic_open(
        &self,
        now_ms: u32,
        arbitrator: &t3k_hooks::InputArbitrator,
    ) {
        let was_open = self.qs_open.swap(true, Ordering::AcqRel);
        if !was_open {
            self.qs_optimistic_since_ms
                .store(now_ms.max(1), Ordering::Release);
        }
        arbitrator.set_context_bit(input_context_bits::QUICK_SWITCH_ACTIVE, true);
    }

    /// 非搜索锁定态下松开 Alt / 修饰键（零闪烁速切或正常提交切窗）时，立即同步清理 P1 乐观 `qs_open` 与上下文位，
    /// 彻底杜绝同 tick 速切或 IPC 丢包导致的永久键盘黑洞；若 P3 恰好处于搜索锁定态，P3 会立即 force 回推纠偏。
    pub(crate) fn clear_qs_open_on_release_if_not_search_locked(
        &self,
        arbitrator: &t3k_hooks::InputArbitrator,
    ) -> bool {
        self.qs_alt_session.store(false, Ordering::Release);
        self.qs_same_app_session.store(false, Ordering::Release);
        if self.qs_search_locked.load(Ordering::Acquire) {
            return false;
        }
        self.qs_open.store(false, Ordering::Release);
        self.qs_optimistic_since_ms.store(0, Ordering::Release);
        self.qs_has_query.store(false, Ordering::Release);
        arbitrator.set_context_bit(input_context_bits::QUICK_SWITCH_ACTIVE, false);
        true
    }

    /// 孤儿乐观 `qs_open` 兜底自愈：若 P1 曾乐观置位 `qs_open=true` 但超过超时窗口仍未获 P3 权威确认，
    /// 且当前无活跃 Alt 会话与搜索锁定，自动复位为 `false`，确保物理上永不发生永久吞键死锁。
    pub(crate) fn heal_unconfirmed_optimistic_qs_open(
        &self,
        now_ms: u32,
        arbitrator: &t3k_hooks::InputArbitrator,
    ) -> bool {
        if !self.qs_open.load(Ordering::Acquire) {
            return false;
        }
        let since = self.qs_optimistic_since_ms.load(Ordering::Acquire);
        if since == 0 {
            return false;
        }
        if self.qs_alt_session.load(Ordering::Acquire)
            || self.qs_same_app_session.load(Ordering::Acquire)
            || self.qs_search_locked.load(Ordering::Acquire)
        {
            return false;
        }
        if now_ms.wrapping_sub(since) >= QS_OPTIMISTIC_UNCONFIRMED_TIMEOUT_MS {
            self.qs_open.store(false, Ordering::Release);
            self.qs_optimistic_since_ms.store(0, Ordering::Release);
            self.qs_has_query.store(false, Ordering::Release);
            arbitrator.set_context_bit(input_context_bits::QUICK_SWITCH_ACTIVE, false);
            return true;
        }
        false
    }

    /// Overlay 退出或崩溃重建时复位瞬态交互标志，防止卡键或误拦截。
    pub fn reset_transient_overlay_state(&self) {
        self.qs_open.store(false, Ordering::Release);
        self.qs_optimistic_since_ms.store(0, Ordering::Release);
        self.qs_search_locked.store(false, Ordering::Release);
        self.qs_has_query.store(false, Ordering::Release);
        self.qs_alt_session.store(false, Ordering::Release);
        self.qs_same_app_session.store(false, Ordering::Release);
        self.snap_overlay_visible.store(false, Ordering::Release);
        self.snap_dragging.store(false, Ordering::Release);
        self.snap_right_click_swallow_up
            .store(false, Ordering::Release);
        self.alt_drag_active.store(false, Ordering::Release);
        self.alt_drag_is_resize.store(false, Ordering::Release);
        self.alt_drag_has_sent_move.store(false, Ordering::Release);
        if let Ok(mut tr) = self.phys_tracker.try_lock() {
            tr.reset_transient();
        }
    }

    pub fn pinned_count(&self) -> u32 {
        self.pinned_count.load(Ordering::Acquire)
    }

    pub fn tray_minimized_count(&self) -> u32 {
        self.tray_minimized_count.load(Ordering::Acquire)
    }

    fn is_alt_drag_excluded(&self, proc_name: &str) -> bool {
        if proc_name.is_empty() {
            return false;
        }
        let lower = proc_name.to_ascii_lowercase();
        self.alt_drag_excluded
            .try_read()
            .map(|g| g.contains(&lower))
            .unwrap_or(false)
    }
}

/// 解析同应用切窗组合键（如 `Alt+\`` / `Ctrl+\`` / `Alt+Q`），返回 `(mod_mask, vk)`。
pub fn parse_same_app_hotkey_spec(raw: &str) -> Option<(u8, u32)> {
    let trimmed = raw.trim();
    if trimmed.is_empty() {
        return None;
    }
    let def = HotkeyDef::from_str_def(trimmed)?;
    if def.virtual_key == 0 || def.modifiers.bits() == 0 {
        return None;
    }
    let mut mask = 0u8;
    if def.modifiers.contains(ModKey::ALT) {
        mask |= APP_MOD_MASK_ALT;
    }
    if def.modifiers.contains(ModKey::CTRL) {
        mask |= APP_MOD_MASK_CTRL;
    }
    if def.modifiers.contains(ModKey::SHIFT) {
        mask |= APP_MOD_MASK_SHIFT;
    }
    if def.modifiers.contains(ModKey::WIN) {
        mask |= APP_MOD_MASK_WIN;
    }
    Some((mask, def.virtual_key))
}

// ── 2. 14 项 WindowKit 具名全局热键 + 0..9 布局数字热键动态同步 ─────────────

/// 1:1 对齐 C++ `WindowKitController::syncHotkeysLocked()`：
/// 按当前总开关与 8 大子功能开关增量差量同步全部 14 项具名热键与 0..9 布局数字热键。
pub fn sync_window_manager_hotkeys(coord: &Arc<P1RuntimeCoordinator>) {
    let (enabled, settings) = load_normalized_wm_state(coord.config_store());
    WindowManagerLiveState::global().refresh_from_settings(enabled, &settings);

    let Some(hk_mgr) = coord.hotkey_manager() else {
        return;
    };

    #[derive(Clone)]
    struct DesiredHk {
        binding: String,
        action: String,
        arg: Value,
    }

    let mut desired: BTreeMap<String, DesiredHk> = BTreeMap::new();
    if enabled && has_any_active_feature(enabled, &settings) {
        let features = settings.get("features");
        let hotkeys = settings.get("hotkeys");
        let feat_on = |k: &str| {
            features
                .and_then(|f| f.get(k))
                .and_then(Value::as_bool)
                .unwrap_or(false)
        };

        for &(cfg_key, reg_name, feat_key, action_name, default_binding) in
            WINDOW_MANAGER_HOTKEY_SPECS
        {
            if !feat_on(feat_key) {
                continue;
            }
            let mut binding = hotkeys
                .and_then(|h| h.get(cfg_key))
                .and_then(Value::as_str)
                .map(str::trim)
                .map(String::from)
                .unwrap_or_else(|| default_binding.to_string());

            // 特殊保护：若 openQuickSwitch 被配为 Alt+Tab，交给低级钩子通道而非重复注册全局热键
            if cfg_key == "openQuickSwitch" {
                let compact: String = binding
                    .chars()
                    .filter(|c| !c.is_whitespace())
                    .map(|c| c.to_ascii_lowercase())
                    .collect();
                if compact == "alt+tab" || compact == "alt+shift+tab" {
                    binding.clear();
                }
            }

            desired.insert(
                reg_name.to_string(),
                DesiredHk {
                    binding,
                    action: action_name.to_string(),
                    arg: Value::Null,
                },
            );
        }

        // 为绑定了 0..=9 快捷数字的自定义布局动态注册 Ctrl+Alt+Win+{digit}
        if feat_on("snapZones")
            && let Some(layouts) = settings
                .pointer("/snapZones/layouts")
                .and_then(Value::as_array)
        {
            for lay in layouts {
                if let Some(digit) = lay.get("hotkeyDigit").and_then(Value::as_i64)
                    && (0..=9).contains(&digit)
                {
                    let reg_name = format!("WindowKit: Layout Hotkey {digit}");
                    desired.insert(
                        reg_name,
                        DesiredHk {
                            binding: format!("Ctrl+Alt+Win+{digit}"),
                            action: "apply_layout_hotkey_digit".to_string(),
                            arg: json!({ "digit": digit, "lParam": digit }),
                        },
                    );
                }
            }
        }
    }

    let next_snap: BTreeMap<String, String> = desired
        .iter()
        .map(|(k, v)| (k.clone(), v.binding.clone()))
        .collect();

    let live = WindowManagerLiveState::global();
    let prev_snap = {
        let g = live
            .registered_hotkeys
            .lock()
            .unwrap_or_else(|p| p.into_inner());
        if *g == next_snap {
            return;
        }
        g.clone()
    };

    // 1. 注销已移除或快捷键发生变更的条目
    for (reg_name, old_binding) in &prev_snap {
        if next_snap.get(reg_name) != Some(old_binding) {
            hk_mgr.unregister_hotkey(reg_name);
        }
    }

    // 2. 注册新增或变更的条目
    let mut actual_snap: BTreeMap<String, String> = BTreeMap::new();
    for (reg_name, info) in desired {
        if prev_snap.get(&reg_name) == Some(&info.binding) {
            actual_snap.insert(reg_name, info.binding);
            continue;
        }
        let def = if info.binding.is_empty() {
            HotkeyDef::default()
        } else {
            HotkeyDef::from_str_def(&info.binding).unwrap_or_default()
        };
        let coord_cb = Arc::clone(coord);
        let act = info.action.clone();
        let arg = info.arg.clone();
        let cb: HookHotkeyCallback = Arc::new(move || {
            let c = Arc::clone(&coord_cb);
            let a = act.clone();
            let p = arg.clone();
            let _ = thread::Builder::new()
                .name("t3k-wm-hotkey".to_string())
                .spawn(move || {
                    let _ = super::exec_window_manager_action(&c, &a, p, false);
                });
        });
        let prefer_hook = def.modifiers.contains(ModKey::WIN);
        hk_mgr.register_hotkey(reg_name.clone(), def, cb, prefer_hook, false);
        actual_snap.insert(reg_name, info.binding);
    }

    if let Ok(mut g) = live.registered_hotkeys.lock() {
        *g = actual_snap;
    }
    t3k_info!(
        "窗口管理热键对账完成: enabled={}, registered_count={}",
        enabled,
        next_snap.len()
    );
}

// ── 3. P1 零阻塞键盘/鼠标输入仲裁槽位桥接（Rule-R8）────────────────────────

fn send_wm_input_to_overlay_nonblocking(
    coord: &Arc<P1RuntimeCoordinator>,
    method: &'static str,
    payload: Value,
) {
    let env = HostEnvelope::cmd("windowManager", method, payload);
    if coord.registry().send_resident_envelope(
        ResidentRole::OverlayHost,
        &env,
        OutboundPriority::ControlHigh,
    ) {
        return;
    }
    // 仅在 OverlayHost 意外休眠时后台一次性冷唤醒并重投，绝不阻塞 1000Hz 钩子线程
    let reg = Arc::clone(coord.registry());
    let br = Arc::clone(coord.bridge());
    let c_sync = Arc::clone(coord);
    let ts = monotonic_ms();
    let _ = thread::Builder::new()
        .name("t3k-wm-input-wake".to_string())
        .spawn(move || {
            if reg
                .ensure_resident(ResidentRole::OverlayHost, Some(br), None, true, ts)
                .is_ok()
            {
                super::push_window_manager_config_to_overlay(&c_sync);
                let _ = reg.send_resident_envelope(
                    ResidentRole::OverlayHost,
                    &env,
                    OutboundPriority::ControlHigh,
                );
            }
        });
}

#[inline]
fn is_alt_vk(vk: u32) -> bool {
    vk == VK_LMENU || vk == VK_RMENU || vk == VK_MENU
}

#[inline]
fn is_modifier_vk(vk: u32) -> bool {
    matches!(
        vk,
        VK_LMENU
            | VK_RMENU
            | VK_MENU
            | VK_LCONTROL
            | VK_RCONTROL
            | VK_CONTROL
            | VK_LSHIFT
            | VK_RSHIFT
            | VK_SHIFT
            | VK_LWIN
            | VK_RWIN
    )
}

#[inline]
const fn app_mod_mask_to_same_app_mods(app_mask: u8) -> u32 {
    let mut out = 0u32;
    if (app_mask & APP_MOD_MASK_ALT) != 0 {
        out |= SAME_APP_MOD_ALT;
    }
    if (app_mask & APP_MOD_MASK_CTRL) != 0 {
        out |= SAME_APP_MOD_CTRL;
    }
    if (app_mask & APP_MOD_MASK_SHIFT) != 0 {
        out |= SAME_APP_MOD_SHIFT;
    }
    if (app_mask & APP_MOD_MASK_WIN) != 0 {
        out |= SAME_APP_MOD_WIN;
    }
    out
}

/// 挂载 P1 `InputArbitrator` 的 `KeyboardSlotKind::ContextPriority` 与 `MouseSlotKind::PreIntercept` 槽位，
/// 将 Alt+Tab / 同应用速切 / QuickSwitch 全量键盘导航 / Alt+拖拽 / 零阻塞透明度滚轮 / 分屏右键与滚轮切布局 100% 接通至 P3。
pub fn wire_window_manager_input_slots(coord: &Arc<P1RuntimeCoordinator>) {
    let (enabled, settings) = load_normalized_wm_state(coord.config_store());
    WindowManagerLiveState::global().refresh_from_settings(enabled, &settings);

    // 1. 键盘槽：KeyboardSlotKind::ContextPriority
    let c_kb = Arc::clone(coord);
    coord.arbitrator().set_keyboard_slot(
        KeyboardSlotKind::ContextPriority,
        input_context_bits::DEFAULT_KEYBOARD_BYPASS_MASK
            | input_context_bits::CAPTURE_OVERLAY
            | input_context_bits::SCROLL_OVERLAY
            | input_context_bits::WINDOW_PICKER_MODAL,
        Some(Arc::new(move |ev| {
            let live = WindowManagerLiveState::global();
            let flags = live.flags.load(Ordering::Relaxed);
            if (flags & WM_FLAG_MASTER_ENABLED) == 0 {
                return false;
            }
            if ev.extra_info == TAG_INTERNAL_KB || ev.extra_info == TAG_REMAPPER_OUTPUT {
                return false;
            }

            let vk = ev.vk_code;
            let is_up = ev.is_key_up;
            let is_down = !is_up;
            let now_ms = ev.now_tick_ms as u32;
            let async_mods = query_async_mods_win32(ev.live_logical_mod_mask);
            let ctx_bits = c_kb.arbitrator().context_bits();
            let muted_now = (ctx_bits
                & (input_context_bits::FULLSCREEN | input_context_bits::REMOTE_SESSION))
                != 0;

            let mut tracker = live
                .phys_tracker
                .lock()
                .unwrap_or_else(|p| p.into_inner());
            let prev_phys = tracker.record_key_event(
                vk,
                ev.scan_code,
                ev.ll_flags,
                now_ms,
                is_down,
                is_up,
            );

            // 陈旧物理修饰键 60ms/250ms 自愈 + 卡滞 Alt 会话自动收尾
            let qs_alt_active_now = live.qs_alt_session.load(Ordering::Acquire);
            if tracker.heal_and_check_stale_session(now_ms, async_mods, qs_alt_active_now) {
                live.clear_qs_open_on_release_if_not_search_locked(c_kb.arbitrator());
                tracker.qs_alt_session_start_ms = 0;
                tracker.alt_menu_mask_sent = false;
                drop(tracker);
                send_wm_input_to_overlay_nonblocking(&c_kb, "inputAltReleased", json!({}));
                return false;
            }

            // A. 松开修饰键 -> 结束 Alt+Tab / 同应用切换会话 + Alt 菜单栏抑制兜底（放行物理修饰键本身防止卡键）
            if is_up {
                let qs_open_now = live.qs_open.load(Ordering::Acquire);
                let qs_alt_now = live.qs_alt_session.load(Ordering::Acquire);
                if should_reset_native_alt_tab_session_on_alt_up(
                    vk,
                    true,
                    ev.is_injected,
                    ev.extra_info,
                    tracker.phys_mods,
                    async_mods.lalt,
                    async_mods.ralt,
                ) {
                    tracker.native_session.active = false;
                    tracker.native_session.last_active_time_ms = 0;
                }

                let (trigger_alt_release, healed_phys) = should_trigger_alt_release_commit(
                    vk,
                    true,
                    ev.is_injected,
                    ev.extra_info,
                    tracker.phys_mods,
                    async_mods.lalt,
                    async_mods.ralt,
                    qs_open_now,
                    qs_alt_now,
                );
                tracker.phys_mods = healed_phys;

                let mut release_same_app = false;
                if is_modifier_vk(vk) && live.qs_same_app_session.load(Ordering::Acquire) {
                    let req_mods = live.same_app_mods.load(Ordering::Relaxed) as u8;
                    let released_req = ((req_mods & APP_MOD_MASK_ALT) != 0 && is_alt_vk(vk))
                        || ((req_mods & APP_MOD_MASK_CTRL) != 0
                            && matches!(vk, VK_LCONTROL | VK_RCONTROL | VK_CONTROL))
                        || ((req_mods & APP_MOD_MASK_WIN) != 0
                            && matches!(vk, VK_LWIN | VK_RWIN));
                    if released_req && live.qs_same_app_session.swap(false, Ordering::AcqRel) {
                        release_same_app = true;
                    }
                }

                let need_alt_up_mask = is_alt_vk(vk)
                    && (tracker.phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) == 0
                    && should_send_alt_up_fallback_mask(
                        tracker.alt_menu_mask_sent,
                        tracker.mouse_alt_combo_pending,
                        trigger_alt_release || release_same_app,
                    );
                if is_alt_vk(vk) && (tracker.phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) == 0 {
                    tracker.alt_menu_mask_sent = false;
                    tracker.mouse_alt_combo_pending = false;
                    tracker.qs_alt_session_start_ms = 0;
                }
                if trigger_alt_release || release_same_app {
                    live.clear_qs_open_on_release_if_not_search_locked(c_kb.arbitrator());
                }
                drop(tracker);

                if need_alt_up_mask {
                    suppress_alt_menu_activation();
                }
                if trigger_alt_release || release_same_app {
                    send_wm_input_to_overlay_nonblocking(&c_kb, "inputAltReleased", json!({}));
                }
                return false;
            }

            // B. 协调原生 Alt+Tab 互斥会话 + 解析融合修饰键（过滤 AltGr 伪 LCtrl）
            tracker.native_session = reconcile_native_alt_tab_session_before_dispatch(
                tracker.native_session,
                vk,
                is_down,
                ev.is_injected,
                prev_phys,
                tracker.phys_mods,
                ev.ll_flags,
                async_mods,
                now_ms,
            );
            let eff_mods = resolve_effective_mods(tracker.phys_mods, ev.ll_flags, async_mods);

            let qs_enabled = (flags & WM_FLAG_QS_ALT_TAB) != 0;
            let same_app_enabled = (flags & WM_FLAG_QS_SAME_APP) != 0;
            let same_app_vk = live.same_app_vk.load(Ordering::Relaxed);
            let same_app_app_mods = live.same_app_mods.load(Ordering::Relaxed) as u8;
            let same_app_mods = app_mod_mask_to_same_app_mods(same_app_app_mods);
            let jis_conflict = if same_app_enabled && vk == same_app_vk {
                is_japanese_ime_hankaku_conflict(vk, ev.scan_code, foreground_hkl_raw_win32())
            } else {
                false
            };

            let _ = live.heal_unconfirmed_optimistic_qs_open(now_ms, c_kb.arbitrator());
            let qs_open = live.qs_open.load(Ordering::Acquire);
            let qs_alt_session = live.qs_alt_session.load(Ordering::Acquire);
            let qs_search_locked = live.qs_search_locked.load(Ordering::Acquire);
            let has_query = live.qs_has_query.load(Ordering::Acquire);

            let outcome = evaluate_quick_switch_hook_step(
                vk,
                is_down,
                is_up,
                eff_mods,
                muted_now,
                qs_enabled,
                same_app_enabled,
                same_app_vk,
                same_app_mods,
                jis_conflict,
                qs_open,
                qs_alt_session,
                qs_search_locked,
                has_query,
                tracker.native_session,
                now_ms,
                is_foreground_native_switcher_win32,
            );
            tracker.native_session = outcome.native_session;

            match outcome.decision {
                HookQsDecision::PassThrough => false,
                HookQsDecision::SwallowOnly => true,
                HookQsDecision::AltTabStep { reverse, same_app } => {
                    let was_active = if same_app {
                        live.qs_same_app_session.swap(true, Ordering::AcqRel)
                    } else {
                        live.qs_alt_session.swap(true, Ordering::AcqRel)
                    };
                    if !was_active {
                        tracker.qs_alt_session_start_ms = now_ms;
                    }
                    let phys_alt_held = (tracker.phys_mods & (PHYS_MOD_LALT | PHYS_MOD_RALT)) != 0
                        || eff_mods.alt;
                    let fg_cls = foreground_window_class_win32();
                    let need_mask = !tracker.alt_menu_mask_sent
                        && should_send_alt_menu_suppress_mask(was_active, phys_alt_held, &fg_cls);
                    if need_mask {
                        tracker.alt_menu_mask_sent = true;
                    }
                    // 乐观置位 qs_open + QUICK_SWITCH_ACTIVE，彻底消灭跨进程回传 1~3ms 时间窗内的连敲漏键竞态
                    live.mark_qs_optimistic_open(now_ms, c_kb.arbitrator());
                    drop(tracker);

                    if eff_mods.alt {
                        c_kb.arbitrator().notify_alt_combo_consumed();
                    }
                    if need_mask {
                        suppress_alt_menu_activation();
                    }
                    send_wm_input_to_overlay_nonblocking(
                        &c_kb,
                        "inputAltTab",
                        json!({ "reverse": reverse, "sameApp": same_app }),
                    );
                    true
                }
                HookQsDecision::QuickSwitchKey { vk: key_vk, mod_mask } => {
                    drop(tracker);
                    if eff_mods.alt {
                        c_kb.arbitrator().notify_alt_combo_consumed();
                    }
                    send_wm_input_to_overlay_nonblocking(
                        &c_kb,
                        "inputQsKey",
                        json!({ "vk": key_vk, "modMask": mod_mask }),
                    );
                    true
                }
            }
        })),
    );

    // 2. 鼠标槽：MouseSlotKind::PreIntercept
    let c_ms = Arc::clone(coord);
    coord.arbitrator().set_mouse_slot(
        MouseSlotKind::PreIntercept,
        input_context_bits::DEFAULT_MOUSE_BYPASS_MASK
            | input_context_bits::CAPTURE_OVERLAY
            | input_context_bits::SCROLL_OVERLAY
            | input_context_bits::WINDOW_PICKER_MODAL,
        Some(Arc::new(move |ev| {
            let live = WindowManagerLiveState::global();
            let flags = live.flags.load(Ordering::Relaxed);
            if (flags & WM_FLAG_MASTER_ENABLED) == 0 {
                return false;
            }
            if ev.extra_info == TAG_INTERNAL_MOUSE || ev.extra_info == TAG_REMAPPER_OUTPUT {
                return false;
            }

            const WM_MOUSEMOVE: u32 = 0x0200;
            const WM_LBUTTONDOWN: u32 = 0x0201;
            const WM_LBUTTONUP: u32 = 0x0202;
            const WM_RBUTTONDOWN: u32 = 0x0204;
            const WM_RBUTTONUP: u32 = 0x0205;
            const WM_MOUSEWHEEL: u32 = 0x020A;

            // A. 配对吞噬 SnapZones 右键触发后的 WM_RBUTTONUP，杜绝弹出目标窗右键菜单
            if ev.msg == WM_RBUTTONUP
                && live
                    .snap_right_click_swallow_up
                    .swap(false, Ordering::AcqRel)
            {
                return true;
            }

            // B. QuickSwitch 面板外部点击关闭
            if live.qs_open.load(Ordering::Acquire)
                && matches!(ev.msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN)
            {
                send_wm_input_to_overlay_nonblocking(
                    &c_ms,
                    "inputQsOutsideClick",
                    json!({ "x": ev.x, "y": ev.y }),
                );
                return false;
            }

            // C. Alt+拖拽移动 / Alt+右键缩放正在进行中（240Hz 4ms 节流 + 末帧精准 flush）
            if live.alt_drag_active.load(Ordering::Acquire) {
                match ev.msg {
                    WM_MOUSEMOVE => {
                        live.last_alt_drag_x.store(ev.x, Ordering::Relaxed);
                        live.last_alt_drag_y.store(ev.y, Ordering::Relaxed);
                        let now = ev.timestamp_ms;
                        let prev = live.last_alt_drag_move_ms.load(Ordering::Relaxed);
                        let sent_any = live.alt_drag_has_sent_move.load(Ordering::Relaxed);
                        if should_emit_alt_drag_move(now, prev, sent_any) {
                            live.last_alt_drag_move_ms.store(now, Ordering::Relaxed);
                            live.alt_drag_has_sent_move.store(true, Ordering::Relaxed);
                            live.last_alt_drag_sent_x.store(ev.x, Ordering::Relaxed);
                            live.last_alt_drag_sent_y.store(ev.y, Ordering::Relaxed);
                            send_wm_input_to_overlay_nonblocking(
                                &c_ms,
                                "inputAltDrag",
                                json!({ "phase": "move", "x": ev.x, "y": ev.y }),
                            );
                        }
                        return false;
                    }
                    WM_LBUTTONUP if !live.alt_drag_is_resize.load(Ordering::Relaxed) => {
                        live.alt_drag_active.store(false, Ordering::Release);
                        live.alt_drag_has_sent_move.store(false, Ordering::Release);
                        let last_sent_x = live.last_alt_drag_sent_x.load(Ordering::Relaxed);
                        let last_sent_y = live.last_alt_drag_sent_y.load(Ordering::Relaxed);
                        if ev.x != last_sent_x || ev.y != last_sent_y {
                            send_wm_input_to_overlay_nonblocking(
                                &c_ms,
                                "inputAltDrag",
                                json!({ "phase": "move", "x": ev.x, "y": ev.y }),
                            );
                        }
                        send_wm_input_to_overlay_nonblocking(
                            &c_ms,
                            "inputAltDrag",
                            json!({ "phase": "end", "x": ev.x, "y": ev.y }),
                        );
                        return true;
                    }
                    WM_RBUTTONUP if live.alt_drag_is_resize.load(Ordering::Relaxed) => {
                        live.alt_drag_active.store(false, Ordering::Release);
                        live.alt_drag_has_sent_move.store(false, Ordering::Release);
                        let last_sent_x = live.last_alt_drag_sent_x.load(Ordering::Relaxed);
                        let last_sent_y = live.last_alt_drag_sent_y.load(Ordering::Relaxed);
                        if ev.x != last_sent_x || ev.y != last_sent_y {
                            send_wm_input_to_overlay_nonblocking(
                                &c_ms,
                                "inputAltDrag",
                                json!({ "phase": "move", "x": ev.x, "y": ev.y }),
                            );
                        }
                        send_wm_input_to_overlay_nonblocking(
                            &c_ms,
                            "inputAltDrag",
                            json!({ "phase": "end", "x": ev.x, "y": ev.y }),
                        );
                        return true;
                    }
                    _ => {}
                }
            }

            // D. Alt+左键拖动 / Alt+右键缩放起手（基于光标下方真实窗口判定，避让自有浮层与桌面）
            if (flags & WM_FLAG_ALT_DRAG) != 0
                && matches!(ev.msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN)
            {
                let async_mods = query_async_mods_win32(0);
                let alt_held = async_mods.alt || async_mods.lalt || async_mods.ralt;
                let ctrl_held = async_mods.lctrl || async_mods.rctrl;
                let need_ctrl = (flags & WM_FLAG_ALT_DRAG_CTRL) != 0;
                if alt_held && !async_mods.shift && !async_mods.win && (ctrl_held == need_ctrl) {
                    let target_info = window_info_at_point_win32(ev.x, ev.y);
                    let bypass_class = is_tools3000_interactive_overlay_class(&target_info.class_name)
                        || is_system_shell_desktop_class(&target_info.class_name);
                    let target_proc = if !target_info.process_name.is_empty() {
                        target_info.process_name
                    } else {
                        c_ms.foreground_process_name()
                    };
                    if !bypass_class && !live.is_alt_drag_excluded(&target_proc) {
                        let is_resize = ev.msg == WM_RBUTTONDOWN;
                        if let Ok(mut tr) = live.phys_tracker.try_lock() {
                            tr.mouse_alt_combo_pending = true;
                            tr.alt_menu_mask_sent = true;
                        }
                        c_ms.arbitrator().notify_alt_combo_consumed();
                        suppress_alt_menu_activation();
                        live.alt_drag_is_resize.store(is_resize, Ordering::Release);
                        live.alt_drag_has_sent_move.store(false, Ordering::Release);
                        live.last_alt_drag_move_ms
                            .store(ev.timestamp_ms, Ordering::Relaxed);
                        live.last_alt_drag_x.store(ev.x, Ordering::Relaxed);
                        live.last_alt_drag_y.store(ev.y, Ordering::Relaxed);
                        live.last_alt_drag_sent_x.store(ev.x, Ordering::Relaxed);
                        live.last_alt_drag_sent_y.store(ev.y, Ordering::Relaxed);
                        live.alt_drag_active.store(true, Ordering::Release);
                        send_wm_input_to_overlay_nonblocking(
                            &c_ms,
                            "inputAltDrag",
                            json!({
                                "phase": if is_resize { "beginResize" } else { "beginMove" },
                                "x": ev.x,
                                "y": ev.y,
                            }),
                        );
                        return true;
                    }
                }
            }

            // E. 拖拽窗口中右键触发分屏吸附（仅在 P3 真实处于拖拽态时拦截，并配对吞掉 WM_RBUTTONUP）
            if (flags & WM_FLAG_SNAP_RIGHT_CLICK) != 0
                && ev.msg == WM_RBUTTONDOWN
                && live.snap_dragging.load(Ordering::Acquire)
                && is_left_button_held_win32()
            {
                live.snap_right_click_swallow_up
                    .store(true, Ordering::Release);
                send_wm_input_to_overlay_nonblocking(&c_ms, "inputSnapRightClick", json!({}));
                return true;
            }

            // F. 分屏热区真正可见且具备多套布局时，滚轮循环切换布局（避免与 Alt+滚轮调透冲突）
            if (flags & WM_FLAG_SNAP_WHEEL_CYCLE) != 0 && ev.msg == WM_MOUSEWHEEL {
                let wheel_delta = ((ev.mouse_data >> 16) & 0xFFFF) as u16 as i16;
                let async_mods = query_async_mods_win32(0);
                let alt_held = async_mods.alt || async_mods.lalt || async_mods.ralt;
                if let Some(step) = should_intercept_snap_wheel(
                    live.snap_overlay_visible.load(Ordering::Acquire),
                    true,
                    live.has_multiple_snap_layouts.load(Ordering::Acquire),
                    alt_held,
                    (flags & WM_FLAG_OPACITY_WHEEL) != 0,
                    wheel_delta,
                ) {
                    send_wm_input_to_overlay_nonblocking(
                        &c_ms,
                        "inputSnapCycleLayout",
                        json!({ "step": step }),
                    );
                    return true;
                }
            }

            // G. 透明度滚轮（Rule-R1 绝对零 SendMessageTimeoutW！双轨：Alt+滚轮 + 纯本地几何标题栏带滚轮）
            if (flags & WM_FLAG_OPACITY_WHEEL) != 0 && ev.msg == WM_MOUSEWHEEL {
                let wheel_delta = ((ev.mouse_data >> 16) & 0xFFFF) as u16 as i16;
                if wheel_delta != 0 {
                    let async_mods = query_async_mods_win32(0);
                    let alt_held = async_mods.alt || async_mods.lalt || async_mods.ralt;
                    let ctrl_held = async_mods.lctrl || async_mods.rctrl;
                    let by_alt_wheel = alt_held && !ctrl_held && !async_mods.shift && !async_mods.win;
                    let no_mods = !alt_held && !ctrl_held && !async_mods.shift && !async_mods.win;

                    if by_alt_wheel {
                        let target_info = window_info_at_point_win32(ev.x, ev.y);
                        // 守护 #393：贴图/截图等 Tools3000 自有浮层保留 Alt+滚轮 1% 精细缩放，仅武装 Alt 菜单防弹标记
                        if is_tools3000_interactive_overlay_class(&target_info.class_name) {
                            if let Ok(mut tr) = live.phys_tracker.try_lock() {
                                tr.mouse_alt_combo_pending = true;
                            }
                            c_ms.arbitrator().notify_alt_combo_consumed();
                            return false;
                        }
                        if !is_system_shell_desktop_class(&target_info.class_name) {
                            if let Ok(mut tr) = live.phys_tracker.try_lock() {
                                tr.mouse_alt_combo_pending = true;
                                tr.alt_menu_mask_sent = true;
                            }
                            c_ms.arbitrator().notify_alt_combo_consumed();
                            suppress_alt_menu_activation();
                            send_wm_input_to_overlay_nonblocking(
                                &c_ms,
                                "inputOpacityWheel",
                                json!({ "delta": wheel_delta }),
                            );
                            return true;
                        }
                    } else if no_mods && is_cursor_over_local_titlebar_win32(ev.x, ev.y) {
                        send_wm_input_to_overlay_nonblocking(
                            &c_ms,
                            "inputOpacityWheel",
                            json!({ "delta": wheel_delta }),
                        );
                        return true;
                    }
                }
            }

            false
        })),
    );
}

#[derive(Default)]
struct PointWindowInfo {
    class_name: String,
    process_name: String,
}

#[inline]
fn query_async_mods_win32(fallback_logical: u8) -> AsyncModSnapshot {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            GetAsyncKeyState, VK_LCONTROL, VK_LMENU, VK_LWIN, VK_MENU, VK_RCONTROL, VK_RMENU,
            VK_RWIN, VK_SHIFT,
        };
        let is_down = |vk: i32| (GetAsyncKeyState(vk) as u16 & 0x8000) != 0;
        let lalt = is_down(VK_LMENU.0 as i32);
        let ralt = is_down(VK_RMENU.0 as i32);
        let alt = is_down(VK_MENU.0 as i32) || lalt || ralt;
        let lctrl = is_down(VK_LCONTROL.0 as i32);
        let rctrl = is_down(VK_RCONTROL.0 as i32);
        let shift = is_down(VK_SHIFT.0 as i32);
        let win = is_down(VK_LWIN.0 as i32) || is_down(VK_RWIN.0 as i32);
        let _ = fallback_logical;
        AsyncModSnapshot {
            lalt,
            ralt,
            alt,
            lctrl,
            rctrl,
            shift,
            win,
        }
    }
    #[cfg(not(windows))]
    {
        AsyncModSnapshot {
            lalt: (fallback_logical & APP_MOD_MASK_ALT) != 0,
            ralt: false,
            alt: (fallback_logical & APP_MOD_MASK_ALT) != 0,
            lctrl: (fallback_logical & APP_MOD_MASK_CTRL) != 0,
            rctrl: false,
            shift: (fallback_logical & APP_MOD_MASK_SHIFT) != 0,
            win: (fallback_logical & APP_MOD_MASK_WIN) != 0,
        }
    }
}

#[inline]
fn is_left_button_held_win32() -> bool {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::Input::KeyboardAndMouse::{GetAsyncKeyState, VK_LBUTTON};
        (GetAsyncKeyState(VK_LBUTTON.0 as i32) as u16 & 0x8000) != 0
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn foreground_window_class_win32() -> String {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow};
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return String::new();
        }
        let mut buf = [0u16; 128];
        let len = GetClassNameW(fg, &mut buf);
        if len > 0 {
            String::from_utf16_lossy(&buf[..len as usize])
        } else {
            String::new()
        }
    }
    #[cfg(not(windows))]
    {
        String::new()
    }
}

fn is_foreground_native_switcher_win32() -> bool {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::WindowsAndMessaging::{GetClassNameW, GetForegroundWindow};
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return false;
        }
        let mut buf = [0u16; 128];
        let len = GetClassNameW(fg, &mut buf);
        if len <= 0 {
            return false;
        }
        let cls = String::from_utf16_lossy(&buf[..len as usize]);
        let proc_name = query_hwnd_process_basename_win32(fg);
        is_windows_native_task_switcher_class(
            &cls,
            (!proc_name.is_empty()).then_some(proc_name.as_str()),
        )
    }
    #[cfg(not(windows))]
    {
        false
    }
}

fn foreground_hkl_raw_win32() -> usize {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::Input::KeyboardAndMouse::GetKeyboardLayout;
        use windows::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, GetWindowThreadProcessId,
        };
        let fg = GetForegroundWindow();
        if fg.0.is_null() {
            return 0;
        }
        let tid = GetWindowThreadProcessId(fg, None);
        if tid == 0 {
            return 0;
        }
        GetKeyboardLayout(tid).0 as usize
    }
    #[cfg(not(windows))]
    {
        0
    }
}

#[cfg(windows)]
unsafe fn query_hwnd_process_basename_win32(
    hwnd: windows::Win32::Foundation::HWND,
) -> String {
    use windows::Win32::Foundation::CloseHandle;
    use windows::Win32::System::Threading::{
        OpenProcess, PROCESS_NAME_WIN32, PROCESS_QUERY_LIMITED_INFORMATION,
        QueryFullProcessImageNameW,
    };
    use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;
    use windows::core::PWSTR;

    let mut pid = 0u32;
    unsafe {
        let _ = GetWindowThreadProcessId(hwnd, Some(&mut pid));
    }
    if pid == 0 {
        return String::new();
    }
    let Ok(handle) = (unsafe { OpenProcess(PROCESS_QUERY_LIMITED_INFORMATION, false, pid) }) else {
        return String::new();
    };
    let mut buf = [0u16; 260];
    let mut len = buf.len() as u32;
    let ok = unsafe {
        QueryFullProcessImageNameW(handle, PROCESS_NAME_WIN32, PWSTR(buf.as_mut_ptr()), &mut len)
            .is_ok()
    };
    unsafe {
        let _ = CloseHandle(handle);
    }
    if !ok || len == 0 {
        return String::new();
    }
    let full = String::from_utf16_lossy(&buf[..len as usize]);
    full.rsplit(['\\', '/']).next().unwrap_or(&full).to_string()
}

fn window_info_at_point_win32(x: i32, y: i32) -> PointWindowInfo {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Foundation::POINT;
        use windows::Win32::UI::WindowsAndMessaging::{
            GA_ROOT, GetAncestor, GetClassNameW, WindowFromPoint,
        };
        let h = WindowFromPoint(POINT { x, y });
        if h.0.is_null() {
            return PointWindowInfo::default();
        }
        let root = GetAncestor(h, GA_ROOT);
        let target = if root.0.is_null() { h } else { root };
        let mut cls_buf = [0u16; 128];
        let cls_len = GetClassNameW(target, &mut cls_buf);
        let class_name = if cls_len > 0 {
            String::from_utf16_lossy(&cls_buf[..cls_len as usize])
        } else {
            String::new()
        };
        let process_name = query_hwnd_process_basename_win32(target);
        PointWindowInfo {
            class_name,
            process_name,
        }
    }
    #[cfg(not(windows))]
    {
        let _ = (x, y);
        PointWindowInfo::default()
    }
}

/// 纯本地 0-`SendMessage` 标题栏几何命中测试（耗时 `<5us`，100% 遵守 Rule-R1 零跨进程阻塞红线）。
fn is_cursor_over_local_titlebar_win32(x: i32, y: i32) -> bool {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Foundation::{POINT, RECT};
        use windows::Win32::UI::WindowsAndMessaging::{
            GA_ROOT, GWL_STYLE, GetAncestor, GetClassNameW, GetSystemMetrics, GetWindowLongW,
            GetWindowRect, IsIconic, IsZoomed, SM_CXPADDEDBORDER, SM_CYCAPTION, SM_CYSIZEFRAME,
            WS_CAPTION, WindowFromPoint,
        };
        #[link(name = "user32")]
        unsafe extern "system" {
            fn GetDpiForWindow(hwnd: windows::Win32::Foundation::HWND) -> u32;
            fn GetSystemMetricsForDpi(nindex: i32, dpi: u32) -> i32;
        }
        let h = WindowFromPoint(POINT { x, y });
        if h.0.is_null() {
            return false;
        }
        let root = GetAncestor(h, GA_ROOT);
        let target = if root.0.is_null() { h } else { root };

        let mut cls_buf = [0u16; 128];
        let cls_len = GetClassNameW(target, &mut cls_buf);
        if cls_len > 0 {
            let cls = String::from_utf16_lossy(&cls_buf[..cls_len as usize]);
            if is_tools3000_interactive_overlay_class(&cls) || is_system_shell_desktop_class(&cls) {
                return false;
            }
        }

        let style = GetWindowLongW(target, GWL_STYLE) as u32;
        let has_caption = (style & WS_CAPTION.0) == WS_CAPTION.0;
        let is_min = IsIconic(target).as_bool();
        let is_max = IsZoomed(target).as_bool();
        let mut rect = RECT::default();
        if GetWindowRect(target, &mut rect).is_err() {
            return false;
        }

        let dpi = GetDpiForWindow(target).max(96);
        let caption_h = GetSystemMetricsForDpi(SM_CYCAPTION.0, dpi)
            .max(GetSystemMetrics(SM_CYCAPTION))
            .clamp(24, 68);
        let frame_y = (GetSystemMetricsForDpi(SM_CYSIZEFRAME.0, dpi)
            + GetSystemMetricsForDpi(SM_CXPADDEDBORDER.0, dpi))
        .clamp(4, 24);
        let right_buttons_w = (144 * dpi as i32) / 96;

        is_point_in_local_titlebar_band(
            x,
            y,
            rect.left,
            rect.top,
            rect.right,
            rect.bottom,
            has_caption,
            is_min,
            is_max,
            caption_h,
            frame_y,
            right_buttons_w,
        )
    }
    #[cfg(not(windows))]
    {
        let _ = (x, y);
        false
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::window_manager_ctrl::schema::build_default_window_manager_settings;

    #[test]
    fn live_state_flags_reflect_enabled_features_precisely() {
        let live = WindowManagerLiveState::new();
        let mut settings = build_default_window_manager_settings();
        live.refresh_from_settings(false, &settings);
        assert_eq!(live.flags.load(Ordering::Relaxed), 0);

        settings["features"]["quickSwitch"] = json!(true);
        settings["quickSwitch"]["sameAppEnabled"] = json!(true);
        settings["features"]["altDrag"] = json!(true);
        settings["features"]["opacity"] = json!(true);
        settings["features"]["snapZones"] = json!(true);
        settings["snapZones"]["triggerMode"] = json!("right_click");
        live.refresh_from_settings(true, &settings);

        let f = live.flags.load(Ordering::Relaxed);
        assert_ne!(f & WM_FLAG_MASTER_ENABLED, 0);
        assert_ne!(f & WM_FLAG_QS_ALT_TAB, 0);
        assert_ne!(f & WM_FLAG_QS_SAME_APP, 0);
        assert_ne!(f & WM_FLAG_ALT_DRAG, 0);
        assert_ne!(f & WM_FLAG_OPACITY_WHEEL, 0);
        assert_ne!(f & WM_FLAG_SNAP_RIGHT_CLICK, 0);
        assert_ne!(f & WM_FLAG_SNAP_WHEEL_CYCLE, 0);
        assert!(live.is_alt_drag_excluded("blender.exe"));
        assert!(!live.is_alt_drag_excluded("notepad.exe"));
    }

    #[test]
    fn parse_same_app_hotkey_handles_alt_backtick() {
        let parsed = parse_same_app_hotkey_spec("Alt+`").expect("Alt+` must parse");
        assert_eq!(parsed.0, APP_MOD_MASK_ALT);
        assert_eq!(parsed.1, 0xC0);
    }

    #[test]
    fn fast_alt_tab_release_clears_optimistic_qs_open_and_prevents_key_swallow_deadlock() {
        let live = WindowManagerLiveState::new();
        let arb = t3k_hooks::InputArbitrator::new(None);

        live.qs_alt_session.store(true, Ordering::Release);
        live.mark_qs_optimistic_open(10_000, &arb);
        assert!(live.qs_open.load(Ordering::Acquire));
        assert_ne!(
            arb.context_bits() & input_context_bits::QUICK_SWITCH_ACTIVE,
            0
        );

        // 零闪烁速切松开 Alt（非搜索锁定态）：必须立即复位 qs_open 与上下文位，绝不遗留永久吞键
        assert!(live.clear_qs_open_on_release_if_not_search_locked(&arb));
        assert!(!live.qs_open.load(Ordering::Acquire));
        assert!(!live.qs_alt_session.load(Ordering::Acquire));
        assert_eq!(
            arb.context_bits() & input_context_bits::QUICK_SWITCH_ACTIVE,
            0
        );
    }

    #[test]
    fn search_locked_quick_switch_survives_alt_release() {
        let live = WindowManagerLiveState::new();
        let arb = t3k_hooks::InputArbitrator::new(None);

        live.mark_qs_optimistic_open(20_000, &arb);
        live.apply_overlay_runtime_state(
            &json!({ "qsOpen": true, "qsSearchLocked": true, "qsHasQuery": true }),
            &arb,
        );
        assert_eq!(live.qs_optimistic_since_ms.load(Ordering::Acquire), 0);

        // 已进入搜索锁定态后松开 Alt，面板仍需保持打开接管打字与 Esc
        assert!(!live.clear_qs_open_on_release_if_not_search_locked(&arb));
        assert!(live.qs_open.load(Ordering::Acquire));
        assert!(live.qs_search_locked.load(Ordering::Acquire));
        assert_ne!(
            arb.context_bits() & input_context_bits::QUICK_SWITCH_ACTIVE,
            0
        );
    }

    #[test]
    fn unconfirmed_optimistic_qs_open_auto_heals_after_timeout() {
        let live = WindowManagerLiveState::new();
        let arb = t3k_hooks::InputArbitrator::new(None);

        live.mark_qs_optimistic_open(30_000, &arb);
        // 超时前保持乐观打开
        assert!(!live.heal_unconfirmed_optimistic_qs_open(30_500, &arb));
        assert!(live.qs_open.load(Ordering::Acquire));
        // 超过 1500ms 且无活跃 Alt 会话/搜索锁定时自动自愈
        assert!(live.heal_unconfirmed_optimistic_qs_open(31_600, &arb));
        assert!(!live.qs_open.load(Ordering::Acquire));
        assert_eq!(
            arb.context_bits() & input_context_bits::QUICK_SWITCH_ACTIVE,
            0
        );
    }
}
