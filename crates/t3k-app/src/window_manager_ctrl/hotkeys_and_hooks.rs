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
use std::sync::atomic::{AtomicBool, AtomicU32, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock, RwLock};
use std::thread;

use serde_json::{Value, json};
use t3k_hooks::arbitrator::{KeyboardSlotKind, MouseSlotKind, input_context_bits};
use t3k_hooks::constants::{
    APP_MOD_MASK_ALT, APP_MOD_MASK_CTRL, APP_MOD_MASK_SHIFT, APP_MOD_MASK_WIN,
    TAG_INTERNAL_KB, TAG_INTERNAL_MOUSE, TAG_REMAPPER_OUTPUT, VK_BACK, VK_CONTROL, VK_DOWN,
    VK_ESCAPE, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN, VK_MENU, VK_RCONTROL,
    VK_RETURN, VK_RIGHT, VK_RMENU, VK_RSHIFT, VK_RWIN, VK_SHIFT, VK_SPACE, VK_TAB, VK_UP,
};
use t3k_hooks::keyboard_hook::{HookHotkeyCallback, suppress_alt_menu_activation};
use t3k_hooks::{HotkeyDef, ModKey};
use t3k_ipc::{HostEnvelope, OutboundPriority};
use t3k_logging::t3k_info;

use crate::input_exec::monotonic_ms;
use crate::managed_registry::ResidentRole;
use crate::runtime_wiring::P1RuntimeCoordinator;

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

/// P1 <-> P3 共享的窗口管理热路径原子快照（零锁查询 + 极低成本动态更新）。
pub struct WindowManagerLiveState {
    flags: AtomicU32,
    same_app_vk: AtomicU32,
    same_app_mods: AtomicU32,
    qs_open: AtomicBool,
    qs_search_locked: AtomicBool,
    qs_alt_session: AtomicBool,
    qs_same_app_session: AtomicBool,
    snap_overlay_visible: AtomicBool,
    alt_drag_active: AtomicBool,
    alt_drag_is_resize: AtomicBool,
    last_alt_drag_move_ms: AtomicU64,
    pinned_count: AtomicU32,
    tray_minimized_count: AtomicU32,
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
            qs_search_locked: AtomicBool::new(false),
            qs_alt_session: AtomicBool::new(false),
            qs_same_app_session: AtomicBool::new(false),
            snap_overlay_visible: AtomicBool::new(false),
            alt_drag_active: AtomicBool::new(false),
            alt_drag_is_resize: AtomicBool::new(false),
            last_alt_drag_move_ms: AtomicU64::new(0),
            pinned_count: AtomicU32::new(0),
            tray_minimized_count: AtomicU32::new(0),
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
            arbitrator.set_context_bit(input_context_bits::QUICK_SWITCH_ACTIVE, open);
            if !open {
                self.qs_alt_session.store(false, Ordering::Release);
                self.qs_same_app_session.store(false, Ordering::Release);
                self.qs_search_locked.store(false, Ordering::Release);
                arbitrator.set_context_bit(input_context_bits::QUICK_SWITCH_SEARCH_LOCKED, false);
            }
        }
        if let Some(locked) = payload.get("qsSearchLocked").and_then(Value::as_bool) {
            self.qs_search_locked.store(locked, Ordering::Release);
            arbitrator.set_context_bit(input_context_bits::QUICK_SWITCH_SEARCH_LOCKED, locked);
        }
        if let Some(snap_vis) = payload.get("snapOverlayVisible").and_then(Value::as_bool) {
            self.snap_overlay_visible
                .store(snap_vis, Ordering::Release);
        }
        if let Some(pinned) = payload.get("pinnedCount").and_then(Value::as_u64) {
            self.pinned_count.store(pinned as u32, Ordering::Release);
        }
        if let Some(tray) = payload.get("trayMinimizedCount").and_then(Value::as_u64) {
            self.tray_minimized_count
                .store(tray as u32, Ordering::Release);
        }
    }

    /// Overlay 退出或崩溃重建时复位瞬态交互标志，防止卡键或误拦截。
    pub fn reset_transient_overlay_state(&self) {
        self.qs_open.store(false, Ordering::Release);
        self.qs_search_locked.store(false, Ordering::Release);
        self.qs_alt_session.store(false, Ordering::Release);
        self.qs_same_app_session.store(false, Ordering::Release);
        self.snap_overlay_visible.store(false, Ordering::Release);
        self.alt_drag_active.store(false, Ordering::Release);
        self.alt_drag_is_resize.store(false, Ordering::Release);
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
fn is_qs_nav_vk(vk: u32) -> bool {
    matches!(
        vk,
        VK_UP
            | VK_DOWN
            | VK_LEFT
            | VK_RIGHT
            | VK_RETURN
            | VK_ESCAPE
            | VK_BACK
            | VK_SPACE
            | 0x31..=0x39 // '1'..'9'
            | 0x61..=0x69 // Numpad 1..9
            | 0x57 // 'W' close window
            | 0x54 // 'T' toggle pin
            | 0x4D // 'M' minimize to tray
            | 0x46 // 'F' focus search
            | 0xBF // '/' focus search
    )
}

/// 挂载 P1 `InputArbitrator` 的 `KeyboardSlotKind::ContextPriority` 与 `MouseSlotKind::PreIntercept` 槽位，
/// 将 Alt+Tab / 同应用速切 / QuickSwitch 导航 / Alt+拖拽 / 透明度滚轮 / 分屏右键与滚轮切布局 100% 接通至 P3。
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
            let mods = ev.live_logical_mod_mask;
            let alt_down = (mods & APP_MOD_MASK_ALT) != 0;
            let ctrl_down = (mods & APP_MOD_MASK_CTRL) != 0;
            let shift_down = (mods & APP_MOD_MASK_SHIFT) != 0;
            let win_down = (mods & APP_MOD_MASK_WIN) != 0;

            // A. 松开修饰键 -> 结束 Alt+Tab 或同应用切换会话（放行物理修饰键本身防止卡键）
            if ev.is_key_up {
                if is_alt_vk(vk) && live.qs_alt_session.swap(false, Ordering::AcqRel) {
                    send_wm_input_to_overlay_nonblocking(&c_kb, "inputAltReleased", json!({}));
                } else if is_modifier_vk(vk)
                    && live.qs_same_app_session.load(Ordering::Acquire)
                {
                    let req_mods = live.same_app_mods.load(Ordering::Relaxed) as u8;
                    let released_req = ((req_mods & APP_MOD_MASK_ALT) != 0 && is_alt_vk(vk))
                        || ((req_mods & APP_MOD_MASK_CTRL) != 0
                            && matches!(vk, VK_LCONTROL | VK_RCONTROL | VK_CONTROL))
                        || ((req_mods & APP_MOD_MASK_WIN) != 0
                            && matches!(vk, VK_LWIN | VK_RWIN));
                    if released_req && live.qs_same_app_session.swap(false, Ordering::AcqRel) {
                        send_wm_input_to_overlay_nonblocking(&c_kb, "inputAltReleased", json!({}));
                    }
                }
                return false;
            }

            // B. 全局 Alt+Tab / Alt+Shift+Tab 接管
            if (flags & WM_FLAG_QS_ALT_TAB) != 0
                && vk == VK_TAB
                && alt_down
                && !ctrl_down
                && !win_down
            {
                let was_active = live.qs_alt_session.swap(true, Ordering::AcqRel);
                if !was_active {
                    suppress_alt_menu_activation();
                }
                send_wm_input_to_overlay_nonblocking(
                    &c_kb,
                    "inputAltTab",
                    json!({ "reverse": shift_down, "sameApp": false }),
                );
                return true;
            }

            // C. 同应用速切轨道（默认 Alt+`，支持 Shift 反向）
            if (flags & WM_FLAG_QS_SAME_APP) != 0 {
                let target_vk = live.same_app_vk.load(Ordering::Relaxed);
                let target_mods = live.same_app_mods.load(Ordering::Relaxed) as u8;
                let non_shift_mods = mods & !APP_MOD_MASK_SHIFT;
                let target_non_shift = target_mods & !APP_MOD_MASK_SHIFT;
                if vk == target_vk && target_vk != 0 && non_shift_mods == target_non_shift {
                    let was_active = live.qs_same_app_session.swap(true, Ordering::AcqRel);
                    if !was_active && (target_mods & APP_MOD_MASK_ALT) != 0 {
                        suppress_alt_menu_activation();
                    }
                    let reverse = shift_down && (target_mods & APP_MOD_MASK_SHIFT) == 0;
                    send_wm_input_to_overlay_nonblocking(
                        &c_kb,
                        "inputAltTab",
                        json!({ "reverse": reverse, "sameApp": true }),
                    );
                    return true;
                }
            }

            // D. Quick Switch 面板处于可见态时的快捷按键导航（搜索锁激活时放行字符给原生输入框）
            if live.qs_open.load(Ordering::Acquire) {
                let search_locked = live.qs_search_locked.load(Ordering::Acquire);
                if !search_locked && is_qs_nav_vk(vk) {
                    send_wm_input_to_overlay_nonblocking(
                        &c_kb,
                        "inputQsKey",
                        json!({ "vk": vk, "modMask": mods as u32 }),
                    );
                    return true;
                }
            }

            false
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

            // A. QuickSwitch 面板外部点击关闭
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

            // B. Alt+拖拽移动 / Alt+右键缩放正在进行中
            if live.alt_drag_active.load(Ordering::Acquire) {
                match ev.msg {
                    WM_MOUSEMOVE => {
                        let now = ev.timestamp_ms as u64;
                        let prev = live.last_alt_drag_move_ms.load(Ordering::Relaxed);
                        if now.saturating_sub(prev) >= 8 {
                            live.last_alt_drag_move_ms.store(now, Ordering::Relaxed);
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
                        send_wm_input_to_overlay_nonblocking(
                            &c_ms,
                            "inputAltDrag",
                            json!({ "phase": "end", "x": ev.x, "y": ev.y }),
                        );
                        return true;
                    }
                    WM_RBUTTONUP if live.alt_drag_is_resize.load(Ordering::Relaxed) => {
                        live.alt_drag_active.store(false, Ordering::Release);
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

            // C. Alt+左键拖动 / Alt+右键缩放起手
            if (flags & WM_FLAG_ALT_DRAG) != 0
                && matches!(ev.msg, WM_LBUTTONDOWN | WM_RBUTTONDOWN)
            {
                let (alt_held, ctrl_held, shift_held, win_held) = query_live_modifiers_win32();
                let need_ctrl = (flags & WM_FLAG_ALT_DRAG_CTRL) != 0;
                if alt_held && !shift_held && !win_held && (ctrl_held == need_ctrl) {
                    let fg_proc = c_ms.foreground_process_name();
                    if !live.is_alt_drag_excluded(&fg_proc) {
                        let is_resize = ev.msg == WM_RBUTTONDOWN;
                        suppress_alt_menu_activation();
                        live.alt_drag_is_resize.store(is_resize, Ordering::Release);
                        live.alt_drag_active.store(true, Ordering::Release);
                        live.last_alt_drag_move_ms
                            .store(ev.timestamp_ms as u64, Ordering::Relaxed);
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

            // D. 拖拽窗口中右键触发分屏吸附（right_click 模式）
            if (flags & WM_FLAG_SNAP_RIGHT_CLICK) != 0
                && ev.msg == WM_RBUTTONDOWN
                && is_left_button_held_win32()
            {
                send_wm_input_to_overlay_nonblocking(&c_ms, "inputSnapRightClick", json!({}));
                return true;
            }

            // E. 分屏热区可见时滚轮循环切换布局
            if (flags & WM_FLAG_SNAP_WHEEL_CYCLE) != 0
                && ev.msg == WM_MOUSEWHEEL
                && live.snap_overlay_visible.load(Ordering::Acquire)
            {
                let wheel_delta = ((ev.mouse_data >> 16) & 0xFFFF) as u16 as i16;
                if wheel_delta != 0 {
                    let step = if wheel_delta > 0 { -1 } else { 1 };
                    send_wm_input_to_overlay_nonblocking(
                        &c_ms,
                        "inputSnapCycleLayout",
                        json!({ "step": step }),
                    );
                    return true;
                }
            }

            // F. Alt+滚轮 或 标题栏滚轮调整窗口透明度
            if (flags & WM_FLAG_OPACITY_WHEEL) != 0 && ev.msg == WM_MOUSEWHEEL {
                let wheel_delta = ((ev.mouse_data >> 16) & 0xFFFF) as u16 as i16;
                if wheel_delta != 0 {
                    let (alt_held, ctrl_held, shift_held, win_held) = query_live_modifiers_win32();
                    let by_alt_wheel = alt_held && !ctrl_held && !shift_held && !win_held;
                    let by_titlebar = !alt_held
                        && !ctrl_held
                        && !shift_held
                        && !win_held
                        && is_cursor_over_titlebar_win32(ev.x, ev.y);
                    if by_alt_wheel || by_titlebar {
                        if by_alt_wheel {
                            suppress_alt_menu_activation();
                        }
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

#[inline]
fn query_live_modifiers_win32() -> (bool, bool, bool, bool) {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            GetAsyncKeyState, VK_CONTROL, VK_LWIN, VK_MENU, VK_RWIN, VK_SHIFT,
        };
        let alt = (GetAsyncKeyState(VK_MENU.0 as i32) as u16 & 0x8000) != 0;
        let ctrl = (GetAsyncKeyState(VK_CONTROL.0 as i32) as u16 & 0x8000) != 0;
        let shift = (GetAsyncKeyState(VK_SHIFT.0 as i32) as u16 & 0x8000) != 0;
        let win = ((GetAsyncKeyState(VK_LWIN.0 as i32) as u16 & 0x8000) != 0)
            || ((GetAsyncKeyState(VK_RWIN.0 as i32) as u16 & 0x8000) != 0);
        (alt, ctrl, shift, win)
    }
    #[cfg(not(windows))]
    {
        (false, false, false, false)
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

fn is_cursor_over_titlebar_win32(x: i32, y: i32) -> bool {
    #[cfg(windows)]
    unsafe {
        use windows::Win32::Foundation::{LPARAM, POINT, WPARAM};
        use windows::Win32::UI::WindowsAndMessaging::{
            GA_ROOT, GetAncestor, HTCAPTION, SMTO_ABORTIFHUNG, SendMessageTimeoutW, WM_NCHITTEST,
            WindowFromPoint,
        };
        let h = WindowFromPoint(POINT { x, y });
        if h.0.is_null() {
            return false;
        }
        let root = GetAncestor(h, GA_ROOT);
        let target = if root.0.is_null() { h } else { root };
        let lp = LPARAM((((y as i16 as u16 as usize) << 16) | (x as i16 as u16 as usize)) as isize);
        let mut res = 0usize;
        let ok = SendMessageTimeoutW(
            target,
            WM_NCHITTEST,
            WPARAM(0),
            lp,
            SMTO_ABORTIFHUNG,
            15,
            Some(&mut res),
        );
        ok.0 != 0 && (res as isize) == (HTCAPTION as isize)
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
}
