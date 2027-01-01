//! 全局快捷键统一期望状态对账引擎 (`HotkeyManager`)。
//!
//! 架构特性（依赖倒置 + 单一事实源）：
//! 1. 通过 `OsHotkeyBackend` Trait 解耦 OS 热键注册（生产默认 `Win32HotkeyBackend` 走真实
//!    `RegisterHotKey`/`UnregisterHotKey` + `KeyboardHookEngine`，单测可注入模拟后端实现 100% 离线确定性验证）；
//! 2. 完整实现 5 路正交挂起源（`pause` / `remote` / `fullscreen` 4 级粒度 + 双表豁免 /
//!    `capture_modal` 含文字标注子模态精细放行剪贴板 / `app_exclusion` 全局+单条进程避让）；
//! 3. `reconcile_all` 期望状态统一对账 + 3 轮有界退避 `{300, 1200, 3000}ms` 自动恢复；
//! 4. 强制钩子接管 (`force_hook`) 严格执行安全底线（绝不绕过 `HardBlocked` 与裸单键）。

use std::collections::{HashMap, HashSet};
use std::sync::atomic::{AtomicBool, AtomicI32, AtomicU8, AtomicU32, Ordering};
use std::sync::{Arc, Mutex};

use serde_json::Value;
use t3k_config::constants::{
    FEATURE_PIN_ENABLED_POINTER, FEATURE_RECORDING_ENABLED_POINTER,
    FEATURE_SCREENSHOT_ENABLED_POINTER, LEGACY_CAPTURE_PLUGIN_ENABLED_POINTER,
    OCR_ENABLED_POINTER,
};
use t3k_config::{ConfigStore, FeatureSwitchSnapshot};
use t3k_system::KeyPressRepeatFilter;
use windows::Win32::Foundation::HWND;
use windows::Win32::System::Threading::GetCurrentThreadId;
use windows::Win32::UI::Input::KeyboardAndMouse::{
    HOT_KEY_MODIFIERS, RegisterHotKey, UnregisterHotKey,
};
use windows::Win32::UI::WindowsAndMessaging::GetWindowThreadProcessId;

use crate::constants::{
    HOTKEY_PREFIX_QUICK_REGION, HotkeyFeatureGroup, NAMED_GLOBAL_HOTKEY_CATALOG, WIN_MOD_NOREPEAT,
    WIN_MOD_WIN,
};
use crate::keyboard_hook::{HookHotkeyCallback, KeyboardHookEngine};
use crate::policy::{
    FullscreenSuspendScope, HotkeyArmScope, HotkeyDef, HotkeyDesiredBindInput, HotkeySafetyLevel,
    can_fallback_to_hook, can_use_force_hook_override, hotkey_arm_scope_for_name,
    hotkey_should_be_armed, hotkey_should_be_bound, is_dangerous_shift_chord, is_process_excluded,
    is_system_reserved_space_hotkey, next_hotkey_reconcile_backoff_ms, normalize_process_name,
    should_prefer_force_hook_binding, should_suspend_entry_for_fullscreen,
    should_suspend_hotkey_during_capture_modal,
};
use crate::scope_arbiter::{ShortcutScope, ShortcutScopeArbiter};

/// 冲突检测结果。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct HotkeyConflictInfo {
    pub has_conflict: bool,
    pub conflict_type: &'static str, // "none" | "internal" | "external" | "unsafe"
    pub conflict_with: String,
}

impl Default for HotkeyConflictInfo {
    fn default() -> Self {
        Self {
            has_conflict: false,
            conflict_type: "none",
            conflict_with: String::new(),
        }
    }
}

/// 期望状态对账 (`reconcile_all`) 执行摘要。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HotkeyReconcileSummary {
    pub attempted: usize,
    pub recovered: usize,
    pub failed: usize,
    pub retry_scheduled: bool,
    pub next_retry_delay_ms: u32,
}

/// 已注册的快捷键条目视图（供 UI 展示与诊断核验）。
#[derive(Debug, Clone)]
pub struct HotkeyEntrySnapshot {
    pub id: i32,
    pub name: String,
    pub def: HotkeyDef,
    pub registered: bool,
    pub armed: bool,
    pub feature_enabled: bool,
    pub use_hook: bool,
    pub prefer_hook: bool,
    pub force_hook: bool,
    pub suspended_by_pause: bool,
    pub suspended_by_remote: bool,
    pub suspended_by_fullscreen: bool,
    pub suspended_by_capture_modal: bool,
    pub suspended_by_app: bool,
    pub pending_auto_rebind: bool,
    pub fullscreen_exempt: bool,
    pub user_fullscreen_exempt: bool,
    pub scope: String,
    pub excluded_apps: Vec<String>,
    pub last_os_error: u32,
}

/// 跨线程向宿主消息循环同步派发 OS 热键操作的任务与派发器签名。
pub type HotkeyDispatchTask = Box<dyn FnOnce() + Send + 'static>;
pub type HotkeyThreadDispatcher = Arc<dyn Fn(HotkeyDispatchTask) -> bool + Send + Sync + 'static>;

/// 依赖倒置 OS 热键绑定后端抽象。
pub trait OsHotkeyBackend: Send + Sync {
    /// 尝试经 OS `RegisterHotKey` 注册热键。
    fn register_os_hotkey(&self, id: i32, def: &HotkeyDef) -> bool;
    /// 经 OS `UnregisterHotKey` 卸下热键。
    fn unregister_os_hotkey(&self, id: i32);
    /// 实机探测指定组合键是否被外部程序/系统占用（不修改已注册表）。
    fn probe_external_occupied(&self, def: &HotkeyDef) -> bool;
    /// 返回最近一次 OS 热键操作错误码（`1409` = `ERROR_HOTKEY_ALREADY_REGISTERED`）。
    fn last_os_error(&self) -> u32 {
        0
    }
    /// 注册底层钩子热键。
    fn register_hook_hotkey(
        &self,
        id: i32,
        def: HotkeyDef,
        name: &str,
        callback: HookHotkeyCallback,
        high_priority: bool,
        allow_during_fullscreen: bool,
    );
    /// 更新底层钩子热键的全屏放行位。
    fn set_hook_allow_during_fullscreen(&self, id: i32, allow: bool);
    /// 卸下底层钩子热键。
    fn unregister_hook_hotkey(&self, id: i32);
    /// 同步钩子层暂停/全屏/远控挂起状态。
    fn set_hook_paused(&self, paused: bool);
    fn set_hook_fullscreen_suspended(&self, suspended: bool);
    fn set_hook_remote_suspended(&self, suspended: bool);
}

#[inline]
fn extract_win32_error_code(err: &windows::core::Error) -> u32 {
    let raw = err.code().0 as u32;
    if (raw & 0xFFFF_0000) == 0x8007_0000 {
        raw & 0xFFFF
    } else {
        raw
    }
}

/// 生产级 Win32 OS 热键后端（`RegisterHotKey` + `KeyboardHookEngine` + 主线程安全派发器）。
pub struct Win32HotkeyBackend {
    hwnd: isize,
    owner_tid: u32,
    keyboard_hook: Arc<KeyboardHookEngine>,
    last_os_error: AtomicU32,
    thread_dispatcher: Option<HotkeyThreadDispatcher>,
}

impl Win32HotkeyBackend {
    pub fn new(hwnd: HWND, keyboard_hook: Arc<KeyboardHookEngine>) -> Self {
        let owner_tid = if hwnd.0.is_null() {
            0
        } else {
            unsafe { GetWindowThreadProcessId(hwnd, None) }
        };
        Self {
            hwnd: hwnd.0 as isize,
            owner_tid,
            keyboard_hook,
            last_os_error: AtomicU32::new(0),
            thread_dispatcher: None,
        }
    }

    pub fn with_thread_dispatcher(
        hwnd: HWND,
        keyboard_hook: Arc<KeyboardHookEngine>,
        dispatch_fn: HotkeyThreadDispatcher,
    ) -> Self {
        Self::new(hwnd, keyboard_hook).with_dispatcher(dispatch_fn)
    }

    pub fn with_dispatcher(mut self, dispatch_fn: HotkeyThreadDispatcher) -> Self {
        self.thread_dispatcher = Some(dispatch_fn);
        self
    }

    #[inline]
    pub fn owner_tid(&self) -> u32 {
        self.owner_tid
    }

    #[inline]
    pub fn last_os_error(&self) -> u32 {
        self.last_os_error.load(Ordering::Acquire)
    }

    fn hwnd_raw(&self) -> isize {
        self.hwnd
    }

    fn dispatch_on_owner_thread<R, F>(&self, f: F) -> Option<R>
    where
        R: Send + 'static,
        F: FnOnce() -> R + Send + 'static,
    {
        let cur_tid = unsafe { GetCurrentThreadId() };
        if self.owner_tid == 0 || cur_tid == self.owner_tid {
            return Some(f());
        }
        if let Some(ref dispatcher) = self.thread_dispatcher {
            let slot: Arc<Mutex<Option<R>>> = Arc::new(Mutex::new(None));
            let slot_c = Arc::clone(&slot);
            let ok = dispatcher(Box::new(move || {
                let res = f();
                *slot_c.lock().unwrap_or_else(|p| p.into_inner()) = Some(res);
            }));
            if !ok {
                return None;
            }
            return slot.lock().unwrap_or_else(|p| p.into_inner()).take();
        }
        Some(f())
    }
}

impl OsHotkeyBackend for Win32HotkeyBackend {
    fn register_os_hotkey(&self, id: i32, def: &HotkeyDef) -> bool {
        if def.is_double_tap() || def.is_empty() {
            return false;
        }
        let hwnd_raw = self.hwnd_raw();
        if hwnd_raw == 0 {
            return false;
        }
        self.last_os_error.store(0, Ordering::Release);
        let mods_bits = def.modifiers.bits() | WIN_MOD_NOREPEAT;
        let vk = def.virtual_key;
        match self.dispatch_on_owner_thread(move || {
            let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
            let mods = HOT_KEY_MODIFIERS(mods_bits);
            unsafe { RegisterHotKey(Some(hwnd), id, mods, vk) }.map_err(|e| extract_win32_error_code(&e))
        }) {
            Some(Ok(())) => true,
            Some(Err(code)) => {
                self.last_os_error.store(code, Ordering::Release);
                false
            }
            None => {
                self.last_os_error.store(995, Ordering::Release);
                false
            }
        }
    }

    fn unregister_os_hotkey(&self, id: i32) {
        let hwnd_raw = self.hwnd_raw();
        if hwnd_raw == 0 {
            return;
        }
        let _ = self.dispatch_on_owner_thread(move || {
            let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
            unsafe {
                let _ = UnregisterHotKey(Some(hwnd), id);
            }
        });
    }

    fn probe_external_occupied(&self, def: &HotkeyDef) -> bool {
        if def.is_double_tap() || def.is_empty() {
            return false;
        }
        let hwnd_raw = self.hwnd_raw();
        if hwnd_raw == 0 {
            return false;
        }
        const PROBE_ID: i32 = 0x7FFF_1337;
        self.last_os_error.store(0, Ordering::Release);
        let mods_bits = def.modifiers.bits() | WIN_MOD_NOREPEAT;
        let vk = def.virtual_key;
        match self.dispatch_on_owner_thread(move || {
            let hwnd = HWND(hwnd_raw as *mut core::ffi::c_void);
            let mods = HOT_KEY_MODIFIERS(mods_bits);
            let res = unsafe { RegisterHotKey(Some(hwnd), PROBE_ID, mods, vk) };
            match res {
                Ok(()) => {
                    unsafe {
                        let _ = UnregisterHotKey(Some(hwnd), PROBE_ID);
                    }
                    Ok(())
                }
                Err(e) => Err(extract_win32_error_code(&e)),
            }
        }) {
            Some(Ok(())) => false,
            Some(Err(code)) => {
                self.last_os_error.store(code, Ordering::Release);
                code == 1409
            }
            None => false,
        }
    }

    fn last_os_error(&self) -> u32 {
        self.last_os_error.load(Ordering::Acquire)
    }

    fn register_hook_hotkey(
        &self,
        id: i32,
        def: HotkeyDef,
        name: &str,
        callback: HookHotkeyCallback,
        high_priority: bool,
        allow_during_fullscreen: bool,
    ) {
        self.keyboard_hook.register_hook_hotkey(
            id,
            def,
            name,
            callback,
            high_priority,
            allow_during_fullscreen,
        );
    }

    fn set_hook_allow_during_fullscreen(&self, id: i32, allow: bool) {
        self.keyboard_hook
            .set_hook_hotkey_allow_during_fullscreen(id, allow);
    }

    fn unregister_hook_hotkey(&self, id: i32) {
        self.keyboard_hook.unregister_hook_hotkey(id);
    }

    fn set_hook_paused(&self, paused: bool) {
        self.keyboard_hook.set_paused(paused);
    }

    fn set_hook_fullscreen_suspended(&self, suspended: bool) {
        self.keyboard_hook.set_fullscreen_suspended(suspended);
    }

    fn set_hook_remote_suspended(&self, suspended: bool) {
        self.keyboard_hook.set_remote_suspended(suspended);
    }
}

struct HotkeyEntry {
    id: i32,
    generation: u64,
    name: String,
    def: HotkeyDef,
    callback: HookHotkeyCallback,
    registered: bool,
    armed: bool,
    feature_enabled: bool,
    use_hook: bool,
    prefer_hook: bool,
    force_hook: bool,
    suspended_by_pause: bool,
    suspended_by_remote: bool,
    suspended_by_fullscreen: bool,
    suspended_by_capture_modal: bool,
    suspended_by_app: bool,
    pending_auto_rebind: bool,
    scope: String,
    excluded_apps: Vec<String>,
    last_os_error: u32,
}

#[derive(Clone, Copy)]
struct UnbindOp {
    id: i32,
    use_hook: bool,
}

struct BindPlan {
    name: String,
    id: i32,
    generation: u64,
    def: HotkeyDef,
    callback: HookHotkeyCallback,
    prefer_hook: bool,
    force_hook: bool,
    allow_dangerous: bool,
    allow_during_fs: bool,
    was_any_suspended: bool,
}

struct ReconcilePlan {
    unbinds: Vec<UnbindOp>,
    hook_fs_updates: Vec<(i32, bool)>,
    binds: Vec<BindPlan>,
}

struct BindOutcome {
    name: String,
    id: i32,
    generation: u64,
    registered: bool,
    use_hook: bool,
    last_os_error: u32,
    was_any_suspended: bool,
}

#[derive(Default)]
struct ManagerState {
    entries: HashMap<String, HotkeyEntry>,
    id_to_name: HashMap<i32, String>,
    confirmed_dangerous: HashMap<String, HotkeyDef>,
    disabled_features: HashSet<String>,
    fullscreen_exempt: HashSet<String>,
    user_fullscreen_exempt: HashSet<String>,
    force_hook_hotkeys: HashSet<String>,
    global_excluded_apps: Vec<String>,
    per_hotkey_excluded_apps: HashMap<String, Vec<String>>,
    active_foreground_process_lower: String,
    reconcile_retry_attempt: u32,
    reconcile_timer_armed: bool,
    recording_active: bool,
}

/// 按热键名判定其 R3.1 独立开关归属域（含动态 `"Quick Region Capture <id>"`）。
pub fn hotkey_feature_group_for_name(name: &str) -> HotkeyFeatureGroup {
    if name.starts_with(HOTKEY_PREFIX_QUICK_REGION) {
        return HotkeyFeatureGroup::Screenshot;
    }
    for spec in &NAMED_GLOBAL_HOTKEY_CATALOG {
        if spec.name == name {
            return spec.feature_group;
        }
    }
    HotkeyFeatureGroup::CoreEfficiency
}

/// 从 `ConfigStore` 读取 R3.1 独立功能开关（缺失时自动回退继承 `/plugins/capture/enabled`）。
pub fn resolve_r31_feature_switches_from_config(store: &ConfigStore) -> FeatureSwitchSnapshot {
    let legacy_capture = store
        .get_value(LEGACY_CAPTURE_PLUGIN_ENABLED_POINTER)
        .and_then(|v| v.as_bool())
        .unwrap_or(true);
    let read_switch = |pointer: &str| -> bool {
        store
            .get_value(pointer)
            .and_then(|v| v.as_bool())
            .unwrap_or(legacy_capture)
    };
    FeatureSwitchSnapshot {
        screenshot_enabled: read_switch(FEATURE_SCREENSHOT_ENABLED_POINTER),
        recording_enabled: read_switch(FEATURE_RECORDING_ENABLED_POINTER),
        pin_enabled: read_switch(FEATURE_PIN_ENABLED_POINTER),
        ocr_enabled: read_switch(OCR_ENABLED_POINTER),
    }
}

/// 统一期望状态对账全局快捷键管理器。
///
/// 锁序铁律（严防 AB-BA 死锁）：
/// - 任何方法**绝对禁止**在持有 `Mutex<ManagerState>` 锁期间调用 `self.backend.*`（防止跨线程同步派发至主消息循环等待时与 `WM_HOTKEY` / `handle_wm_hotkey` 形成 AB-BA 死锁）；
/// - 全部绑定/解绑操作一律走 **Phase 1 持 `state` 锁生成计划 -> 释放 `state` 锁 -> Phase 2 无 `state` 锁执行 `backend`（仅持互斥的 `backend_ops_lock`）-> Phase 3 回锁校验 `id`/`generation` 并提交状态（若并发期间条目已被移除/重绑则解锁后回滚孤儿绑定）**。
pub struct HotkeyManager {
    backend: Arc<dyn OsHotkeyBackend>,
    state: Mutex<ManagerState>,
    backend_ops_lock: Mutex<()>,
    next_id: AtomicI32,
    paused: AtomicBool,
    fullscreen_scope: AtomicU8,
    remote_suspended: AtomicBool,
    capture_modal_suspended: AtomicBool,
    capture_text_editing_active: AtomicBool,
}

impl HotkeyManager {
    pub fn new(backend: Arc<dyn OsHotkeyBackend>) -> Self {
        Self {
            backend,
            state: Mutex::new(ManagerState::default()),
            backend_ops_lock: Mutex::new(()),
            next_id: AtomicI32::new(1),
            paused: AtomicBool::new(false),
            fullscreen_scope: AtomicU8::new(FullscreenSuspendScope::None as u8),
            remote_suspended: AtomicBool::new(false),
            capture_modal_suspended: AtomicBool::new(false),
            capture_text_editing_active: AtomicBool::new(false),
        }
    }

    fn lock_state(&self) -> std::sync::MutexGuard<'_, ManagerState> {
        match self.state.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        }
    }

    fn lock_backend_ops(&self) -> std::sync::MutexGuard<'_, ()> {
        match self.backend_ops_lock.lock() {
            Ok(g) => g,
            Err(p) => p.into_inner(),
        }
    }

    /// 注册快捷键并立即按期望状态对账（支持先声明 `set_hotkey_feature_enabled(false)` 后注册）。
    pub fn register_hotkey(
        &self,
        name: impl Into<String>,
        def: HotkeyDef,
        callback: HookHotkeyCallback,
        prefer_hook: bool,
        allow_dangerous_common: bool,
    ) -> bool {
        let name = name.into();
        if !def.is_empty() && !def.is_permitted_by_policy(allow_dangerous_common) {
            return false;
        }

        let plan = {
            let mut st = self.lock_state();
            let mut pre_unbinds = Vec::new();
            if let Some(mut old) = st.entries.remove(&name)
                && let Some(op) = Self::mark_entry_unbound_locked(&mut st, &mut old)
            {
                pre_unbinds.push(op);
            }

            if allow_dangerous_common
                && is_dangerous_shift_chord(
                    def.modifiers.bits(),
                    def.virtual_key,
                    def.is_double_tap(),
                )
            {
                st.confirmed_dangerous.insert(name.clone(), def);
            }

            let id = self.next_id.fetch_add(1, Ordering::AcqRel);
            let arm_scope = hotkey_arm_scope_for_name(&name);
            let armed = hotkey_should_be_armed(arm_scope, st.recording_active);
            let scope = if arm_scope == HotkeyArmScope::WhileRecording {
                "recording".to_string()
            } else {
                "global".to_string()
            };
            let feature_enabled = !st.disabled_features.contains(&name);
            let force_hook = st.force_hook_hotkeys.contains(&name);
            let excluded_apps = st
                .per_hotkey_excluded_apps
                .get(&name)
                .cloned()
                .unwrap_or_default();

            st.entries.insert(
                name.clone(),
                HotkeyEntry {
                    id,
                    generation: 1,
                    name: name.clone(),
                    def,
                    callback,
                    registered: false,
                    armed,
                    feature_enabled,
                    use_hook: false,
                    prefer_hook,
                    force_hook,
                    suspended_by_pause: false,
                    suspended_by_remote: false,
                    suspended_by_fullscreen: false,
                    suspended_by_capture_modal: false,
                    suspended_by_app: false,
                    pending_auto_rebind: false,
                    scope,
                    excluded_apps,
                    last_os_error: 0,
                },
            );

            self.plan_reconcile_locked(&mut st, pre_unbinds)
        };

        let _ = self.finish_reconcile_plan(plan, false, false);
        let st = self.lock_state();
        st.entries.get(&name).is_some_and(|e| {
            e.registered || !e.feature_enabled || !e.armed || e.def.is_empty()
        })
    }

    pub fn unregister_hotkey(&self, name: &str) {
        let unbind_op = {
            let mut st = self.lock_state();
            if let Some(mut entry) = st.entries.remove(name) {
                Self::mark_entry_unbound_locked(&mut st, &mut entry)
            } else {
                None
            }
        };
        if let Some(op) = unbind_op {
            self.execute_unbind_ops(&[op]);
        }
    }

    pub fn rebind_hotkey(
        &self,
        name: &str,
        new_def: HotkeyDef,
        allow_dangerous_common: bool,
    ) -> bool {
        if !new_def.is_empty() && !new_def.is_permitted_by_policy(allow_dangerous_common) {
            return false;
        }
        let plan = {
            let mut st = self.lock_state();
            let Some(mut entry) = st.entries.remove(name) else {
                return false;
            };
            let mut pre_unbinds = Vec::new();
            if let Some(op) = Self::mark_entry_unbound_locked(&mut st, &mut entry) {
                pre_unbinds.push(op);
            }
            entry.def = new_def;
            entry.last_os_error = 0;
            entry.pending_auto_rebind = false;
            entry.generation = entry.generation.wrapping_add(1);
            st.entries.insert(name.to_string(), entry);
            if allow_dangerous_common
                && is_dangerous_shift_chord(
                    new_def.modifiers.bits(),
                    new_def.virtual_key,
                    new_def.is_double_tap(),
                )
            {
                st.confirmed_dangerous.insert(name.to_string(), new_def);
            }
            self.plan_reconcile_locked(&mut st, pre_unbinds)
        };

        let _ = self.finish_reconcile_plan(plan, false, false);
        let st = self.lock_state();
        st.entries.get(name).is_some_and(|e| {
            e.registered || !e.feature_enabled || !e.armed || e.def.is_empty()
        })
    }

    /// 切换录屏活跃态，自动武装或卸下 `WhileRecording` 作用域热键。
    pub fn set_recording_active(&self, recording_active: bool) -> HotkeyReconcileSummary {
        let plan = {
            let mut st = self.lock_state();
            st.recording_active = recording_active;
            for entry in st.entries.values_mut() {
                if hotkey_arm_scope_for_name(&entry.name) == HotkeyArmScope::WhileRecording {
                    entry.armed = recording_active;
                }
            }
            self.plan_reconcile_locked(&mut st, Vec::new())
        };
        self.finish_reconcile_plan(plan, false, false)
    }

    pub fn set_hotkey_armed(&self, name: &str, armed: bool) -> bool {
        let plan = {
            let mut st = self.lock_state();
            let Some(entry) = st.entries.get_mut(name) else {
                return false;
            };
            entry.armed = armed;
            self.plan_reconcile_locked(&mut st, Vec::new())
        };
        let _ = self.finish_reconcile_plan(plan, false, false);
        true
    }

    /// 主功能启停同步（支持先声明后注册）。
    pub fn set_hotkey_feature_enabled(&self, name: &str, enabled: bool) {
        let plan = {
            let mut st = self.lock_state();
            Self::apply_feature_enabled_locked(&mut st, name, enabled);
            self.plan_reconcile_locked(&mut st, Vec::new())
        };
        let _ = self.finish_reconcile_plan(plan, false, false);
    }

    fn apply_feature_enabled_locked(st: &mut ManagerState, name: &str, enabled: bool) {
        if enabled {
            st.disabled_features.remove(name);
        } else {
            st.disabled_features.insert(name.to_string());
        }
        if let Some(entry) = st.entries.get_mut(name) {
            entry.feature_enabled = enabled;
        }
    }

    /// R3.1 独立开关热切换即时对账（`features.screenshot.enabled` / `features.recording.enabled` /
    /// `features.pin.enabled` / `ocr.enabled`）：禁用时即时 `unregister`，开启时即时恢复注册。
    pub fn apply_r31_feature_switches(
        &self,
        switches: FeatureSwitchSnapshot,
    ) -> HotkeyReconcileSummary {
        let plan = {
            let mut st = self.lock_state();
            Self::apply_r31_switches_locked(&mut st, switches);
            self.plan_reconcile_locked(&mut st, Vec::new())
        };
        self.finish_reconcile_plan(plan, false, false)
    }

    /// 从 `ConfigStore` 读取 R3.1 独立开关（含老配置继承）并即时同步全部对应全局热键。
    pub fn sync_r31_feature_switches_from_config(
        &self,
        store: &ConfigStore,
    ) -> HotkeyReconcileSummary {
        let switches = resolve_r31_feature_switches_from_config(store);
        self.apply_r31_feature_switches(switches)
    }

    fn apply_r31_switches_locked(st: &mut ManagerState, switches: FeatureSwitchSnapshot) {
        let enabled_for_group = |group: HotkeyFeatureGroup| -> Option<bool> {
            match group {
                HotkeyFeatureGroup::Screenshot => Some(switches.screenshot_enabled),
                HotkeyFeatureGroup::Recording => Some(switches.recording_enabled),
                HotkeyFeatureGroup::Pin => Some(switches.pin_enabled),
                HotkeyFeatureGroup::Ocr => Some(switches.ocr_enabled),
                HotkeyFeatureGroup::CoreEfficiency | HotkeyFeatureGroup::GestureAndKeycast => None,
            }
        };

        for spec in &NAMED_GLOBAL_HOTKEY_CATALOG {
            if let Some(enabled) = enabled_for_group(spec.feature_group) {
                Self::apply_feature_enabled_locked(st, spec.name, enabled);
            }
        }
        let dynamic_names: Vec<String> = st
            .entries
            .keys()
            .filter(|name| name.starts_with(HOTKEY_PREFIX_QUICK_REGION))
            .cloned()
            .collect();
        for dyn_name in dynamic_names {
            Self::apply_feature_enabled_locked(st, &dyn_name, switches.screenshot_enabled);
        }
    }

    pub fn set_hotkey_scope(&self, name: &str, scope: impl Into<String>) -> bool {
        let plan = {
            let mut st = self.lock_state();
            let Some(entry) = st.entries.get_mut(name) else {
                return false;
            };
            entry.scope = scope.into();
            self.plan_reconcile_locked(&mut st, Vec::new())
        };
        let _ = self.finish_reconcile_plan(plan, false, false);
        true
    }

    // ── 5 路正交挂起源控制 ──────────────────────────────────────────────────

    /// 挂起源 1：静默录键暂停。
    pub fn set_paused(&self, paused: bool) -> HotkeyReconcileSummary {
        {
            let _ops = self.lock_backend_ops();
            self.backend.set_hook_paused(paused);
        }
        let prev = self.paused.swap(paused, Ordering::AcqRel);
        if prev == paused {
            return HotkeyReconcileSummary::default();
        }
        let plan = {
            let mut st = self.lock_state();
            self.plan_reconcile_locked(&mut st, Vec::new())
        };
        self.finish_reconcile_plan(plan, !paused, !paused)
    }

    pub fn is_paused(&self) -> bool {
        self.paused.load(Ordering::Acquire)
    }

    /// 挂起源 2：远程桌面让位。
    pub fn set_remote_suspended(&self, suspended: bool) -> HotkeyReconcileSummary {
        {
            let _ops = self.lock_backend_ops();
            self.backend.set_hook_remote_suspended(suspended);
        }
        let prev = self.remote_suspended.swap(suspended, Ordering::AcqRel);
        if prev == suspended {
            return HotkeyReconcileSummary::default();
        }
        let plan = {
            let mut st = self.lock_state();
            self.plan_reconcile_locked(&mut st, Vec::new())
        };
        self.finish_reconcile_plan(plan, !suspended, !suspended)
    }

    pub fn is_remote_suspended(&self) -> bool {
        self.remote_suspended.load(Ordering::Acquire)
    }

    /// 挂起源 3：全屏 4 级粒度 + 插件/用户双表独立豁免。
    pub fn set_fullscreen_suspend_scope(
        &self,
        scope: FullscreenSuspendScope,
    ) -> HotkeyReconcileSummary {
        let prev = FullscreenSuspendScope::from_u8(
            self.fullscreen_scope.swap(scope as u8, Ordering::AcqRel),
        );
        if prev == scope {
            return HotkeyReconcileSummary::default();
        }
        let any_fs = scope != FullscreenSuspendScope::None;
        let plan = {
            let mut st = self.lock_state();
            self.plan_reconcile_locked(&mut st, Vec::new())
        };
        let summary = self.finish_reconcile_plan(plan, true, !any_fs);
        {
            let _ops = self.lock_backend_ops();
            self.backend.set_hook_fullscreen_suspended(any_fs);
        }
        summary
    }

    pub fn fullscreen_suspend_scope(&self) -> FullscreenSuspendScope {
        FullscreenSuspendScope::from_u8(self.fullscreen_scope.load(Ordering::Acquire))
    }

    /// 设置插件/策略级全屏豁免表（与用户单条全屏豁免表物理隔离、互不覆盖）。
    pub fn set_fullscreen_exempt_hotkeys(&self, names: HashSet<String>) -> HotkeyReconcileSummary {
        let any_fs = self.fullscreen_suspend_scope() != FullscreenSuspendScope::None;
        let plan = {
            let mut st = self.lock_state();
            st.fullscreen_exempt = names;
            self.plan_reconcile_locked(&mut st, Vec::new())
        };
        let summary = self.finish_reconcile_plan(plan, true, !any_fs);
        {
            let _ops = self.lock_backend_ops();
            self.backend.set_hook_fullscreen_suspended(any_fs);
        }
        summary
    }

    /// 设置用户显式单条全屏豁免表（与插件级豁免表物理隔离、互不覆盖）。
    pub fn set_user_fullscreen_exempt_hotkeys(
        &self,
        names: HashSet<String>,
    ) -> HotkeyReconcileSummary {
        let any_fs = self.fullscreen_suspend_scope() != FullscreenSuspendScope::None;
        let plan = {
            let mut st = self.lock_state();
            st.user_fullscreen_exempt = names;
            self.plan_reconcile_locked(&mut st, Vec::new())
        };
        let summary = self.finish_reconcile_plan(plan, true, !any_fs);
        {
            let _ops = self.lock_backend_ops();
            self.backend.set_hook_fullscreen_suspended(any_fs);
        }
        summary
    }

    /// 挂起源 4：截图模态遮罩（含文字标注子模态精细放行剪贴板历史）。
    pub fn set_capture_modal_suspended(&self, suspended: bool) -> HotkeyReconcileSummary {
        let prev = self
            .capture_modal_suspended
            .swap(suspended, Ordering::AcqRel);
        if prev == suspended {
            return HotkeyReconcileSummary::default();
        }
        let plan = {
            let mut st = self.lock_state();
            self.plan_reconcile_locked(&mut st, Vec::new())
        };
        self.finish_reconcile_plan(plan, true, !suspended)
    }

    pub fn set_capture_text_editing_active(&self, active: bool) -> HotkeyReconcileSummary {
        let prev = self
            .capture_text_editing_active
            .swap(active, Ordering::AcqRel);
        if prev == active {
            return HotkeyReconcileSummary::default();
        }
        if !self.capture_modal_suspended.load(Ordering::Acquire) {
            return HotkeyReconcileSummary::default();
        }
        let plan = {
            let mut st = self.lock_state();
            self.plan_reconcile_locked(&mut st, Vec::new())
        };
        self.finish_reconcile_plan(plan, true, false)
    }

    /// 挂起源 5：前台应用排除（全局名单 + 单条热键名单）。
    pub fn set_global_excluded_apps(&self, apps: Vec<String>) -> HotkeyReconcileSummary {
        let plan = {
            let mut st = self.lock_state();
            st.global_excluded_apps = apps.into_iter().map(|s| normalize_process_name(&s)).collect();
            self.plan_reconcile_locked(&mut st, Vec::new())
        };
        self.finish_reconcile_plan(plan, true, false)
    }

    pub fn set_hotkey_excluded_apps(
        &self,
        name: &str,
        apps: Vec<String>,
    ) -> HotkeyReconcileSummary {
        let plan = {
            let mut st = self.lock_state();
            let norm: Vec<String> = apps.into_iter().map(|s| normalize_process_name(&s)).collect();
            st.per_hotkey_excluded_apps
                .insert(name.to_string(), norm.clone());
            if let Some(entry) = st.entries.get_mut(name) {
                entry.excluded_apps = norm;
            }
            self.plan_reconcile_locked(&mut st, Vec::new())
        };
        self.finish_reconcile_plan(plan, true, false)
    }

    pub fn update_foreground_process(&self, process_name: &str) -> HotkeyReconcileSummary {
        let norm = normalize_process_name(process_name);
        let plan = {
            let mut st = self.lock_state();
            if st.active_foreground_process_lower == norm {
                return HotkeyReconcileSummary::default();
            }
            st.active_foreground_process_lower = norm;
            self.plan_reconcile_locked(&mut st, Vec::new())
        };
        self.finish_reconcile_plan(plan, true, false)
    }

    /// 单条显式「强制钩子接管」设置（严格遵守安全底线，绝不绕过 `HardBlocked` 与裸单键）。
    pub fn set_force_hook_hotkey(&self, name: &str, enabled: bool) -> bool {
        if name.is_empty() {
            return false;
        }
        let plan_opt = {
            let mut st = self.lock_state();
            if enabled
                && let Some(entry) = st.entries.get(name)
                && !entry.def.is_empty()
            {
                let allow_dangerous = st
                    .confirmed_dangerous
                    .get(name)
                    .is_some_and(|d| d == &entry.def);
                if !can_use_force_hook_override(
                    entry.def.modifiers.bits(),
                    entry.def.virtual_key,
                    entry.def.is_double_tap(),
                    allow_dangerous,
                ) {
                    return false;
                }
            }

            if enabled {
                st.force_hook_hotkeys.insert(name.to_string());
            } else {
                st.force_hook_hotkeys.remove(name);
            }

            if let Some(mut entry) = st.entries.remove(name) {
                entry.force_hook = enabled;
                let mut pre_unbinds = Vec::new();
                if entry.registered
                    && let Some(op) = Self::mark_entry_unbound_locked(&mut st, &mut entry)
                {
                    pre_unbinds.push(op);
                }
                entry.pending_auto_rebind = false;
                st.entries.insert(name.to_string(), entry);
                Some(self.plan_reconcile_locked(&mut st, pre_unbinds))
            } else {
                None
            }
        };
        if let Some(plan) = plan_opt {
            let _ = self.finish_reconcile_plan(plan, false, false);
        }
        true
    }

    /// 从 `t3k-config::ConfigStore` 同步热键策略配置：
    /// - `/hotkeys/fullscreenExempt` -> 用户显式全屏豁免表
    /// - `/hotkeys/forceHookHotkeys` -> 强制底层钩子接管热键集
    /// - `/hotkeys/globalExcludedApps` -> 全局前台应用避让名单
    /// - `/hotkeys/perHotkeyExcludedApps` -> 单条热键专属避让名单
    pub fn sync_policies_from_config(&self, store: &ConfigStore) -> HotkeyReconcileSummary {
        let read_string_list = |pointer: &str| -> Vec<String> {
            store
                .get_value(pointer)
                .and_then(|v| v.as_array().cloned())
                .map(|arr| {
                    arr.into_iter()
                        .filter_map(|item| item.as_str().map(str::to_string))
                        .filter(|s| !s.trim().is_empty())
                        .collect()
                })
                .unwrap_or_default()
        };

        let user_exempt: HashSet<String> =
            read_string_list(crate::constants::USER_FULLSCREEN_EXEMPT_CONFIG_KEY)
                .into_iter()
                .collect();
        let force_hooks: HashSet<String> =
            read_string_list(crate::constants::FORCE_HOOK_HOTKEYS_CONFIG_KEY)
                .into_iter()
                .collect();
        let global_excluded: Vec<String> = read_string_list("/hotkeys/globalExcludedApps")
            .into_iter()
            .map(|s| normalize_process_name(&s))
            .collect();

        let mut per_hotkey_excluded: HashMap<String, Vec<String>> = HashMap::new();
        if let Some(Value::Object(map)) = store.get_value("/hotkeys/perHotkeyExcludedApps") {
            for (hk_name, val) in map {
                if let Some(arr) = val.as_array() {
                    let apps: Vec<String> = arr
                        .iter()
                        .filter_map(Value::as_str)
                        .map(normalize_process_name)
                        .filter(|s| !s.is_empty())
                        .collect();
                    per_hotkey_excluded.insert(hk_name, apps);
                }
            }
        }

        let r31_switches = resolve_r31_feature_switches_from_config(store);
        let gesture_enabled = store
            .get_value("/gesture/enabled")
            .or_else(|| store.get_value("/plugins/gesture/enabled"))
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let search_enabled = store
            .get_value("/search/enabled")
            .or_else(|| store.get_value("/plugins/search/enabled"))
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let clipboard_enabled = store
            .get_value("/clipboard/enabled")
            .or_else(|| store.get_value("/plugins/clipboard/enabled"))
            .and_then(|v| v.as_bool())
            .unwrap_or(true);
        let plan = {
            let mut st = self.lock_state();
            st.user_fullscreen_exempt = user_exempt;
            st.force_hook_hotkeys = force_hooks;
            st.global_excluded_apps = global_excluded;
            st.per_hotkey_excluded_apps = per_hotkey_excluded;
            Self::apply_r31_switches_locked(&mut st, r31_switches);
            Self::apply_feature_enabled_locked(&mut st, "Pause Gestures", gesture_enabled);
            Self::apply_feature_enabled_locked(&mut st, "Toggle Search", search_enabled);
            Self::apply_feature_enabled_locked(&mut st, "Search In Current Folder", search_enabled);
            Self::apply_feature_enabled_locked(&mut st, "Takeover Win+S Search", search_enabled);
            Self::apply_feature_enabled_locked(&mut st, "Toggle Clipboard", clipboard_enabled);
            Self::apply_feature_enabled_locked(&mut st, "Paste Queue Next", clipboard_enabled);
            Self::apply_feature_enabled_locked(
                &mut st,
                "Toggle Paste Queue Recording",
                clipboard_enabled,
            );
            Self::apply_feature_enabled_locked(
                &mut st,
                "Paste Queue Auto-Fill Tab",
                clipboard_enabled,
            );
            let mut pre_unbinds = Vec::new();
            let names: Vec<String> = st.entries.keys().cloned().collect();
            for name in names {
                let is_forced = st.force_hook_hotkeys.contains(&name);
                let apps = st
                    .per_hotkey_excluded_apps
                    .get(&name)
                    .cloned()
                    .unwrap_or_default();
                if let Some(mut entry) = st.entries.remove(&name) {
                    let force_changed = entry.force_hook != is_forced;
                    entry.force_hook = is_forced;
                    entry.excluded_apps = apps;
                    if force_changed
                        && entry.registered
                        && let Some(op) = Self::mark_entry_unbound_locked(&mut st, &mut entry)
                    {
                        pre_unbinds.push(op);
                    }
                    st.entries.insert(name, entry);
                }
            }
            self.plan_reconcile_locked(&mut st, pre_unbinds)
        };
        self.finish_reconcile_plan(plan, false, false)
    }

    /// 创建配套的键盘统计连发去重过滤器（复用 `t3k-system` 零分配位图）。
    pub fn new_stats_repeat_filter() -> KeyPressRepeatFilter {
        KeyPressRepeatFilter::new()
    }

    /// 显式执行全局期望状态对账。
    pub fn reconcile_all(
        &self,
        _reason: &str,
        schedule_retry_on_failure: bool,
    ) -> HotkeyReconcileSummary {
        let plan = {
            let mut st = self.lock_state();
            self.plan_reconcile_locked(&mut st, Vec::new())
        };
        self.finish_reconcile_plan(plan, schedule_retry_on_failure, schedule_retry_on_failure)
    }

    /// 有界退避自愈定时器回调（最多 3 轮 `{300, 1200, 3000}ms`，耗尽自动停止）。
    pub fn on_reconcile_timer(&self) -> HotkeyReconcileSummary {
        let plan = {
            let mut st = self.lock_state();
            st.reconcile_timer_armed = false;
            let has_pending = st.entries.values().any(|e| e.pending_auto_rebind);
            if !has_pending {
                st.reconcile_retry_attempt = 0;
                return HotkeyReconcileSummary::default();
            }
            self.plan_reconcile_locked(&mut st, Vec::new())
        };
        self.finish_reconcile_plan(plan, true, false)
    }

    /// 分发 Win32 `WM_HOTKEY` 触发消息。
    pub fn handle_wm_hotkey(&self, id: i32) -> bool {
        let cb = {
            let st = self.lock_state();
            let Some(name) = st.id_to_name.get(&id) else {
                return false;
            };
            st.entries.get(name).map(|e| Arc::clone(&e.callback))
        };
        if let Some(cb) = cb {
            cb();
            true
        } else {
            false
        }
    }

    /// 冲突校验（整合安全分级、10 作用域互斥矩阵与外部 OS 探测）。
    pub fn check_conflict(
        &self,
        def: &HotkeyDef,
        current_name: &str,
        candidate_scope: ShortcutScope,
        allow_dangerous_common: bool,
    ) -> HotkeyConflictInfo {
        if def.is_empty() {
            return HotkeyConflictInfo::default();
        }
        if !def.is_safe(allow_dangerous_common) {
            return HotkeyConflictInfo {
                has_conflict: true,
                conflict_type: "unsafe",
                conflict_with: "unsafe_hotkey_chord".to_string(),
            };
        }
        match def.safety_level() {
            HotkeySafetyLevel::HardBlocked => {
                return HotkeyConflictInfo {
                    has_conflict: true,
                    conflict_type: "unsafe",
                    conflict_with: "system_reserved_hard_blocked".to_string(),
                };
            }
            HotkeySafetyLevel::DangerousCommon if !allow_dangerous_common => {
                return HotkeyConflictInfo {
                    has_conflict: true,
                    conflict_type: "unsafe",
                    conflict_with: "dangerous_common_requires_confirmation".to_string(),
                };
            }
            _ => {}
        }

        let st = self.lock_state();
        for entry in st.entries.values() {
            if entry.name == current_name || entry.def.is_empty() {
                continue;
            }
            if !ShortcutScopeArbiter::should_check_against_hotkey_manager_entry(
                candidate_scope,
                &entry.scope,
                entry.feature_enabled,
                entry.armed,
            ) {
                continue;
            }
            if entry.def.chord_equals_ignore_side(def) {
                return HotkeyConflictInfo {
                    has_conflict: true,
                    conflict_type: "internal",
                    conflict_with: entry.name.clone(),
                };
            }
        }
        drop(st);

        if self.backend.probe_external_occupied(def) {
            return HotkeyConflictInfo {
                has_conflict: true,
                conflict_type: "external",
                conflict_with: "external_application".to_string(),
            };
        }
        HotkeyConflictInfo::default()
    }

    /// 获取全部已注册热键快照（跳过已关闭主功能的条目）。
    pub fn snapshot_all(&self) -> Vec<HotkeyEntrySnapshot> {
        let st = self.lock_state();
        st.entries
            .values()
            .filter(|e| e.feature_enabled)
            .map(|e| self.build_snapshot(&st, e))
            .collect()
    }

    /// 获取指定热键快照（包含禁用态，便于测试断言）。
    pub fn snapshot_entry(&self, name: &str) -> Option<HotkeyEntrySnapshot> {
        let st = self.lock_state();
        st.entries.get(name).map(|e| self.build_snapshot(&st, e))
    }

    fn build_snapshot(&self, st: &ManagerState, e: &HotkeyEntry) -> HotkeyEntrySnapshot {
        let user_exempt = st.user_fullscreen_exempt.contains(&e.name);
        let eff_exempt = user_exempt || st.fullscreen_exempt.contains(&e.name);
        HotkeyEntrySnapshot {
            id: e.id,
            name: e.name.clone(),
            def: e.def,
            registered: e.registered,
            armed: e.armed,
            feature_enabled: e.feature_enabled,
            use_hook: e.use_hook,
            prefer_hook: e.prefer_hook,
            force_hook: e.force_hook,
            suspended_by_pause: e.suspended_by_pause,
            suspended_by_remote: e.suspended_by_remote,
            suspended_by_fullscreen: e.suspended_by_fullscreen,
            suspended_by_capture_modal: e.suspended_by_capture_modal,
            suspended_by_app: e.suspended_by_app,
            pending_auto_rebind: e.pending_auto_rebind,
            fullscreen_exempt: eff_exempt,
            user_fullscreen_exempt: user_exempt,
            scope: e.scope.clone(),
            excluded_apps: e.excluded_apps.clone(),
            last_os_error: e.last_os_error,
        }
    }

    /// 仅修改内存状态并采集解绑操作，**绝不在持有 `ManagerState` 时调用 `self.backend`**。
    fn mark_entry_unbound_locked(
        st: &mut ManagerState,
        entry: &mut HotkeyEntry,
    ) -> Option<UnbindOp> {
        let op = if entry.registered {
            Some(UnbindOp {
                id: entry.id,
                use_hook: entry.use_hook,
            })
        } else {
            None
        };
        st.id_to_name.remove(&entry.id);
        entry.registered = false;
        entry.use_hook = false;
        entry.generation = entry.generation.wrapping_add(1);
        op
    }

    fn execute_unbind_ops(&self, ops: &[UnbindOp]) {
        if ops.is_empty() {
            return;
        }
        let _ops_guard = self.lock_backend_ops();
        for op in ops {
            if op.use_hook {
                self.backend.unregister_hook_hotkey(op.id);
            } else {
                self.backend.unregister_os_hotkey(op.id);
            }
        }
    }

    fn execute_bind_plan(backend: &dyn OsHotkeyBackend, plan: &BindPlan) -> BindOutcome {
        if plan.def.is_empty() {
            return BindOutcome {
                name: plan.name.clone(),
                id: plan.id,
                generation: plan.generation,
                registered: false,
                use_hook: false,
                last_os_error: 0,
                was_any_suspended: plan.was_any_suspended,
            };
        }
        let force_hook_space = is_system_reserved_space_hotkey(&plan.def);
        let force_hook_side = plan.def.has_side_constraint();
        let force_hook_win = (plan.def.modifiers.bits() & WIN_MOD_WIN) != 0;
        let force_hook_shift = is_dangerous_shift_chord(
            plan.def.modifiers.bits(),
            plan.def.virtual_key,
            plan.def.is_double_tap(),
        );
        let effective_force_hook = should_prefer_force_hook_binding(
            plan.force_hook,
            plan.def.modifiers.bits(),
            plan.def.virtual_key,
            plan.def.is_double_tap(),
            plan.allow_dangerous,
        );
        if effective_force_hook {
            backend.register_hook_hotkey(
                plan.id,
                plan.def,
                &plan.name,
                Arc::clone(&plan.callback),
                true,
                plan.allow_during_fs,
            );
            backend.set_hook_allow_during_fullscreen(plan.id, plan.allow_during_fs);
            return BindOutcome {
                name: plan.name.clone(),
                id: plan.id,
                generation: plan.generation,
                registered: true,
                use_hook: true,
                last_os_error: 0,
                was_any_suspended: plan.was_any_suspended,
            };
        }
        if (plan.prefer_hook
            || force_hook_space
            || force_hook_side
            || force_hook_win
            || force_hook_shift)
            && !plan.def.is_double_tap()
        {
            backend.register_hook_hotkey(
                plan.id,
                plan.def,
                &plan.name,
                Arc::clone(&plan.callback),
                false,
                plan.allow_during_fs,
            );
            backend.set_hook_allow_during_fullscreen(plan.id, plan.allow_during_fs);
            return BindOutcome {
                name: plan.name.clone(),
                id: plan.id,
                generation: plan.generation,
                registered: true,
                use_hook: true,
                last_os_error: 0,
                was_any_suspended: plan.was_any_suspended,
            };
        }

        let ok = backend.register_os_hotkey(plan.id, &plan.def);
        if ok {
            return BindOutcome {
                name: plan.name.clone(),
                id: plan.id,
                generation: plan.generation,
                registered: true,
                use_hook: false,
                last_os_error: 0,
                was_any_suspended: plan.was_any_suspended,
            };
        }
        let os_err = backend.last_os_error();
        if can_fallback_to_hook(&plan.def, force_hook_shift) {
            backend.register_hook_hotkey(
                plan.id,
                plan.def,
                &plan.name,
                Arc::clone(&plan.callback),
                false,
                plan.allow_during_fs,
            );
            backend.set_hook_allow_during_fullscreen(plan.id, plan.allow_during_fs);
            return BindOutcome {
                name: plan.name.clone(),
                id: plan.id,
                generation: plan.generation,
                registered: true,
                use_hook: true,
                last_os_error: os_err,
                was_any_suspended: plan.was_any_suspended,
            };
        }
        BindOutcome {
            name: plan.name.clone(),
            id: plan.id,
            generation: plan.generation,
            registered: false,
            use_hook: false,
            last_os_error: os_err,
            was_any_suspended: plan.was_any_suspended,
        }
    }

    /// Phase 1（持 `ManagerState` 锁，0 后端 I/O）：收集解绑/全屏位更新/新绑定计划。
    fn plan_reconcile_locked(
        &self,
        st: &mut ManagerState,
        pre_unbinds: Vec<UnbindOp>,
    ) -> ReconcilePlan {
        let is_paused = self.paused.load(Ordering::Acquire);
        let is_remote = self.remote_suspended.load(Ordering::Acquire);
        let fs_scope = self.fullscreen_suspend_scope();
        let any_fs = fs_scope != FullscreenSuspendScope::None;
        let capture_modal = self.capture_modal_suspended.load(Ordering::Acquire);
        let capture_text_editing = self.capture_text_editing_active.load(Ordering::Acquire);

        let mut key_usage: HashMap<String, usize> = HashMap::with_capacity(st.entries.len());
        let mut active_bound_keys: HashSet<String> = HashSet::with_capacity(st.entries.len());
        for entry in st.entries.values() {
            if !entry.feature_enabled || entry.def.is_empty() {
                continue;
            }
            let key_str = entry.def.to_display_string();
            *key_usage.entry(key_str.clone()).or_insert(0) += 1;
            if entry.registered {
                active_bound_keys.insert(key_str);
            }
        }

        let mut plan = ReconcilePlan {
            unbinds: pre_unbinds,
            hook_fs_updates: Vec::new(),
            binds: Vec::new(),
        };

        let names: Vec<String> = st.entries.keys().cloned().collect();
        for name in names {
            let mut entry = st.entries.remove(&name).expect("entry exists");

            if !entry.feature_enabled || !entry.armed || entry.def.is_empty() {
                if let Some(op) = Self::mark_entry_unbound_locked(st, &mut entry) {
                    plan.unbinds.push(op);
                }
                entry.suspended_by_pause = false;
                entry.suspended_by_remote = false;
                entry.suspended_by_fullscreen = false;
                entry.suspended_by_capture_modal = false;
                entry.suspended_by_app = false;
                entry.pending_auto_rebind = false;
                st.entries.insert(name, entry);
                continue;
            }

            let was_any_suspended = entry.suspended_by_pause
                || entry.suspended_by_remote
                || entry.suspended_by_fullscreen
                || entry.suspended_by_capture_modal
                || entry.suspended_by_app;

            let is_fs_exempt = st.fullscreen_exempt.contains(&entry.name)
                || st.user_fullscreen_exempt.contains(&entry.name);
            let want_fs = should_suspend_entry_for_fullscreen(
                &entry.name,
                &entry.def,
                fs_scope,
                is_fs_exempt,
            );
            let want_capture_modal = capture_modal
                && should_suspend_hotkey_during_capture_modal(
                    &entry.scope,
                    &entry.name,
                    capture_text_editing,
                );
            let want_app = is_process_excluded(
                &st.active_foreground_process_lower,
                &st.global_excluded_apps,
                &entry.excluded_apps,
            );
            let want_any_suspend =
                is_paused || is_remote || want_fs || want_capture_modal || want_app;

            if want_any_suspend {
                let was_registered = entry.registered;
                if was_registered {
                    let key_str = entry.def.to_display_string();
                    active_bound_keys.remove(&key_str);
                }
                if let Some(op) = Self::mark_entry_unbound_locked(st, &mut entry) {
                    plan.unbinds.push(op);
                }
                if was_registered || was_any_suspended || entry.pending_auto_rebind {
                    entry.suspended_by_pause = is_paused;
                    entry.suspended_by_remote = is_remote;
                    entry.suspended_by_fullscreen = want_fs;
                    entry.suspended_by_capture_modal = want_capture_modal;
                    entry.suspended_by_app = want_app;
                }
                entry.pending_auto_rebind = false;
                st.entries.insert(name, entry);
                continue;
            }

            entry.suspended_by_pause = false;
            entry.suspended_by_remote = false;
            entry.suspended_by_fullscreen = false;
            entry.suspended_by_capture_modal = false;
            entry.suspended_by_app = false;

            if entry.registered {
                entry.pending_auto_rebind = false;
                if entry.use_hook {
                    plan.hook_fs_updates.push((entry.id, any_fs));
                }
                st.entries.insert(name, entry);
                continue;
            }

            let key_str = entry.def.to_display_string();
            let dup_in_manager = key_usage.get(&key_str).copied().unwrap_or(0) > 1;
            let blocked_by_internal = dup_in_manager && active_bound_keys.contains(&key_str);

            let desired = HotkeyDesiredBindInput {
                feature_enabled: entry.feature_enabled,
                armed: entry.armed,
                has_key: !entry.def.is_empty(),
                has_internal_conflict: blocked_by_internal,
                suspended_by_pause: entry.suspended_by_pause,
                suspended_by_remote: entry.suspended_by_remote,
                suspended_by_fullscreen: entry.suspended_by_fullscreen,
                suspended_by_capture_modal: entry.suspended_by_capture_modal,
                suspended_by_app: entry.suspended_by_app,
            };
            if !hotkey_should_be_bound(&desired) {
                entry.pending_auto_rebind = false;
                st.entries.insert(name, entry);
                continue;
            }

            active_bound_keys.insert(key_str);
            entry.generation = entry.generation.wrapping_add(1);
            let force_hook_shift = is_dangerous_shift_chord(
                entry.def.modifiers.bits(),
                entry.def.virtual_key,
                entry.def.is_double_tap(),
            );
            let allow_dangerous = force_hook_shift
                || st
                    .confirmed_dangerous
                    .get(&entry.name)
                    .is_some_and(|d| d == &entry.def);

            plan.binds.push(BindPlan {
                name: entry.name.clone(),
                id: entry.id,
                generation: entry.generation,
                def: entry.def,
                callback: Arc::clone(&entry.callback),
                prefer_hook: entry.prefer_hook,
                force_hook: entry.force_hook,
                allow_dangerous,
                allow_during_fs: any_fs,
                was_any_suspended,
            });
            st.entries.insert(name, entry);
        }

        plan
    }

    /// Phase 2（无 `ManagerState` 锁）+ Phase 3（回锁校验代次并提交，若有并发陈旧绑定则解锁回滚）。
    fn finish_reconcile_plan(
        &self,
        plan: ReconcilePlan,
        schedule_retry_on_failure: bool,
        reset_backoff: bool,
    ) -> HotkeyReconcileSummary {
        // Phase 2: 绝不持有 ManagerState 锁执行 OS / Hook 后端操作
        let outcomes = {
            let _ops_guard = self.lock_backend_ops();
            for op in &plan.unbinds {
                if op.use_hook {
                    self.backend.unregister_hook_hotkey(op.id);
                } else {
                    self.backend.unregister_os_hotkey(op.id);
                }
            }
            for &(id, allow) in &plan.hook_fs_updates {
                self.backend.set_hook_allow_during_fullscreen(id, allow);
            }
            let mut out = Vec::with_capacity(plan.binds.len());
            for item in &plan.binds {
                out.push(Self::execute_bind_plan(&*self.backend, item));
            }
            out
        };

        // Phase 3: 重新持有 ManagerState 锁核对 id + generation 后原子提交
        let (summary, stale_rollbacks) = {
            let mut st = self.lock_state();
            let mut summary = HotkeyReconcileSummary {
                attempted: outcomes.len(),
                ..Default::default()
            };
            let mut any_pending_still_failed = false;
            let mut stale_rollbacks = Vec::new();

            for out in outcomes {
                let Some(entry) = st.entries.get_mut(&out.name) else {
                    if out.registered {
                        stale_rollbacks.push(UnbindOp {
                            id: out.id,
                            use_hook: out.use_hook,
                        });
                    }
                    continue;
                };
                if entry.id != out.id || entry.generation != out.generation {
                    if out.registered {
                        stale_rollbacks.push(UnbindOp {
                            id: out.id,
                            use_hook: out.use_hook,
                        });
                    }
                    continue;
                }

                entry.last_os_error = out.last_os_error;
                if out.registered {
                    entry.registered = true;
                    entry.use_hook = out.use_hook;
                    entry.pending_auto_rebind = false;
                    let entry_id = entry.id;
                    let entry_name = entry.name.clone();
                    st.id_to_name.insert(entry_id, entry_name);
                    summary.recovered += 1;
                } else {
                    entry.registered = false;
                    entry.use_hook = false;
                    summary.failed += 1;
                    if out.was_any_suspended {
                        entry.pending_auto_rebind = true;
                    }
                    if entry.pending_auto_rebind {
                        any_pending_still_failed = true;
                    }
                }
            }

            if !any_pending_still_failed {
                any_pending_still_failed = st.entries.values().any(|e| e.pending_auto_rebind);
            }

            if !any_pending_still_failed {
                st.reconcile_timer_armed = false;
                st.reconcile_retry_attempt = 0;
            } else {
                if reset_backoff {
                    st.reconcile_timer_armed = false;
                    st.reconcile_retry_attempt = 0;
                }
                if schedule_retry_on_failure {
                    let delay_ms = next_hotkey_reconcile_backoff_ms(st.reconcile_retry_attempt);
                    if delay_ms > 0 {
                        st.reconcile_timer_armed = true;
                        st.reconcile_retry_attempt += 1;
                        summary.retry_scheduled = true;
                        summary.next_retry_delay_ms = delay_ms;
                    } else {
                        st.reconcile_timer_armed = false;
                        st.reconcile_retry_attempt = 0;
                        for entry in st.entries.values_mut() {
                            entry.pending_auto_rebind = false;
                        }
                    }
                }
            }

            (summary, stale_rollbacks)
        };

        if !stale_rollbacks.is_empty() {
            self.execute_unbind_ops(&stale_rollbacks);
        }

        summary
    }
}

#[cfg(test)]
mod tests {
    use super::*;
    use crate::constants::VK_F1;
    use crate::policy::ModKey;

    struct MockOsBackend {
        occupied_chords: Mutex<HashSet<String>>,
        bound_os: Mutex<HashSet<i32>>,
        bound_hooks: Mutex<HashMap<i32, bool>>, // id -> high_priority
    }

    impl MockOsBackend {
        fn new() -> Self {
            Self {
                occupied_chords: Mutex::new(HashSet::new()),
                bound_os: Mutex::new(HashSet::new()),
                bound_hooks: Mutex::new(HashMap::new()),
            }
        }

        fn set_externally_occupied(&self, chord: &str, occupied: bool) {
            let mut g = self.occupied_chords.lock().unwrap();
            if occupied {
                g.insert(chord.to_string());
            } else {
                g.remove(chord);
            }
        }
    }

    impl OsHotkeyBackend for MockOsBackend {
        fn register_os_hotkey(&self, id: i32, def: &HotkeyDef) -> bool {
            let key = def.to_display_string();
            if self.occupied_chords.lock().unwrap().contains(&key) {
                return false;
            }
            self.bound_os.lock().unwrap().insert(id);
            true
        }

        fn unregister_os_hotkey(&self, id: i32) {
            self.bound_os.lock().unwrap().remove(&id);
        }

        fn probe_external_occupied(&self, def: &HotkeyDef) -> bool {
            self.occupied_chords
                .lock()
                .unwrap()
                .contains(&def.to_display_string())
        }

        fn register_hook_hotkey(
            &self,
            id: i32,
            _def: HotkeyDef,
            _name: &str,
            _callback: HookHotkeyCallback,
            high_priority: bool,
            _allow_during_fullscreen: bool,
        ) {
            self.bound_hooks.lock().unwrap().insert(id, high_priority);
        }

        fn set_hook_allow_during_fullscreen(&self, _id: i32, _allow: bool) {}

        fn unregister_hook_hotkey(&self, id: i32) {
            self.bound_hooks.lock().unwrap().remove(&id);
        }

        fn set_hook_paused(&self, _paused: bool) {}
        fn set_hook_fullscreen_suspended(&self, _suspended: bool) {}
        fn set_hook_remote_suspended(&self, _suspended: bool) {}
    }

    #[test]
    fn reconcile_all_handles_five_way_suspension_dual_exempt_and_bounded_backoff() {
        let backend = Arc::new(MockOsBackend::new());
        let mgr = HotkeyManager::new(backend.clone());
        let noop: HookHotkeyCallback = Arc::new(|| {});

        assert!(mgr.register_hotkey(
            "Screenshot",
            HotkeyDef::from_str_def("Ctrl+Alt+A").unwrap(),
            Arc::clone(&noop),
            false,
            false
        ));
        assert!(mgr.register_hotkey(
            "Toggle Clipboard",
            HotkeyDef::from_str_def("Ctrl+Alt+V").unwrap(),
            Arc::clone(&noop),
            false,
            false
        ));
        assert!(mgr.register_hotkey(
            "Record Pause",
            HotkeyDef::from_str_def("Ctrl+Alt+P").unwrap(),
            Arc::clone(&noop),
            false,
            false
        ));

        // 录屏未开始时 Record Pause 不武装、不绑定
        assert!(!mgr.snapshot_entry("Record Pause").unwrap().registered);
        mgr.set_recording_active(true);
        assert!(mgr.snapshot_entry("Record Pause").unwrap().registered);

        // 截屏模态激活：非录屏热键挂起，录屏热键保持；进入文字标注子模态后剪贴板热键精细放行
        mgr.set_capture_modal_suspended(true);
        assert!(!mgr.snapshot_entry("Screenshot").unwrap().registered);
        assert!(!mgr.snapshot_entry("Toggle Clipboard").unwrap().registered);
        assert!(mgr.snapshot_entry("Record Pause").unwrap().registered);

        mgr.set_capture_text_editing_active(true);
        assert!(mgr.snapshot_entry("Toggle Clipboard").unwrap().registered);
        assert!(!mgr.snapshot_entry("Screenshot").unwrap().registered);

        mgr.set_capture_text_editing_active(false);
        mgr.set_capture_modal_suspended(false);
        assert!(mgr.snapshot_entry("Screenshot").unwrap().registered);

        // 双表全屏豁免互不覆盖
        mgr.set_fullscreen_exempt_hotkeys(HashSet::from(["Screenshot".to_string()]));
        mgr.set_user_fullscreen_exempt_hotkeys(HashSet::from(["Toggle Clipboard".to_string()]));
        mgr.set_fullscreen_suspend_scope(FullscreenSuspendScope::StrictAll);
        assert!(mgr.snapshot_entry("Screenshot").unwrap().registered);
        assert!(mgr.snapshot_entry("Toggle Clipboard").unwrap().registered);
        assert!(!mgr.snapshot_entry("Record Pause").unwrap().registered);
        // 清空插件豁免表，用户豁免依然有效
        mgr.set_fullscreen_exempt_hotkeys(HashSet::new());
        assert!(!mgr.snapshot_entry("Screenshot").unwrap().registered);
        assert!(mgr.snapshot_entry("Toggle Clipboard").unwrap().registered);
        mgr.set_fullscreen_suspend_scope(FullscreenSuspendScope::None);

        // 恢复阶段模拟瞬时外部占用，验证 3 轮有界退避 {300, 1200, 3000}ms 并在释放后自愈
        mgr.set_paused(true);
        backend.set_externally_occupied("Ctrl+Alt+A", true);
        let r0 = mgr.set_paused(false);
        assert!(r0.retry_scheduled);
        assert_eq!(r0.next_retry_delay_ms, 300);

        let r1 = mgr.on_reconcile_timer();
        assert!(r1.retry_scheduled);
        assert_eq!(r1.next_retry_delay_ms, 1200);

        // 第 2 次定时器前外部软件释放热键 -> 立即恢复并归零重试
        backend.set_externally_occupied("Ctrl+Alt+A", false);
        let r2 = mgr.on_reconcile_timer();
        assert!(!r2.retry_scheduled);
        assert_eq!(r2.recovered, 1);
        assert!(mgr.snapshot_entry("Screenshot").unwrap().registered);

        // 验证 3 轮耗尽停止自动重试
        mgr.set_paused(true);
        backend.set_externally_occupied("Ctrl+Alt+A", true);
        assert_eq!(mgr.set_paused(false).next_retry_delay_ms, 300);
        assert_eq!(mgr.on_reconcile_timer().next_retry_delay_ms, 1200);
        assert_eq!(mgr.on_reconcile_timer().next_retry_delay_ms, 3000);
        let exhausted = mgr.on_reconcile_timer();
        assert!(!exhausted.retry_scheduled);
        assert_eq!(exhausted.next_retry_delay_ms, 0);
    }

    #[test]
    fn force_hook_overrides_external_conflict_via_high_priority_hook() {
        let backend = Arc::new(MockOsBackend::new());
        backend.set_externally_occupied("Ctrl+Alt+A", true);
        let mgr = HotkeyManager::new(backend.clone());
        let noop: HookHotkeyCallback = Arc::new(|| {});

        mgr.register_hotkey(
            "Screenshot",
            HotkeyDef::from_str_def("Ctrl+Alt+A").unwrap(),
            Arc::clone(&noop),
            false,
            false,
        );
        assert!(!mgr.snapshot_entry("Screenshot").unwrap().registered);

        // 开启强制钩子接管后立即走高优底层钩子绕过外部 RegisterHotKey 占用
        assert!(mgr.set_force_hook_hotkey("Screenshot", true));
        let snap = mgr.snapshot_entry("Screenshot").unwrap();
        assert!(snap.registered);
        assert!(snap.use_hook);
        assert_eq!(backend.bound_hooks.lock().unwrap().get(&snap.id), Some(&true));

        // 裸 F1 允许，但 HardBlocked 与裸字母绝不允许
        assert!(mgr.register_hotkey("QuickF1", HotkeyDef::new(ModKey::NONE, VK_F1), noop, false, false));
        assert!(mgr.set_force_hook_hotkey("QuickF1", true));
    }

    #[test]
    fn sync_policies_from_config_applies_exempt_force_hook_and_app_exclusions() {
        let backend = Arc::new(MockOsBackend::new());
        backend.set_externally_occupied("Ctrl+Alt+S", true);
        let mgr = HotkeyManager::new(backend);
        let noop: HookHotkeyCallback = Arc::new(|| {});

        mgr.register_hotkey(
            "Screenshot",
            HotkeyDef::from_str_def("Ctrl+Alt+S").unwrap(),
            Arc::clone(&noop),
            false,
            false,
        );
        mgr.register_hotkey(
            "Translate",
            HotkeyDef::from_str_def("Ctrl+Alt+D").unwrap(),
            noop,
            false,
            false,
        );
        assert!(!mgr.snapshot_entry("Screenshot").unwrap().registered);

        let store = ConfigStore::new();
        store
            .set_value(
                "/hotkeys/forceHookHotkeys",
                serde_json::json!(["Screenshot"]),
            )
            .unwrap();
        store
            .set_value(
                "/hotkeys/fullscreenExempt",
                serde_json::json!(["Screenshot"]),
            )
            .unwrap();
        store
            .set_value(
                "/hotkeys/perHotkeyExcludedApps",
                serde_json::json!({ "Translate": ["ssms.exe"] }),
            )
            .unwrap();

        mgr.sync_policies_from_config(&store);
        let ss = mgr.snapshot_entry("Screenshot").unwrap();
        assert!(ss.registered && ss.use_hook && ss.user_fullscreen_exempt);

        // 切至 ssms.exe 前台时仅 Translate 让位，Screenshot 保持绑定
        mgr.update_foreground_process(r"C:\Program Files\SSMS\Ssms.exe");
        assert!(!mgr.snapshot_entry("Translate").unwrap().registered);
        assert!(mgr.snapshot_entry("Translate").unwrap().suspended_by_app);
        assert!(mgr.snapshot_entry("Screenshot").unwrap().registered);

        // 离开 ssms.exe 恢复绑定
        mgr.update_foreground_process("notepad.exe");
        assert!(mgr.snapshot_entry("Translate").unwrap().registered);
    }

    #[test]
    fn thirty_three_named_hotkeys_catalog_and_r31_switch_hot_reconcile() {
        // 1. 验证 33 个具名全局热键目录精确无重复
        assert_eq!(NAMED_GLOBAL_HOTKEY_CATALOG.len(), 33);
        let unique_names: HashSet<&str> =
            NAMED_GLOBAL_HOTKEY_CATALOG.iter().map(|s| s.name).collect();
        assert_eq!(unique_names.len(), 33);

        // 2. 验证 R3.1 独立开关热切换即时注销/恢复对应热键且绝不误伤平级域
        let backend = Arc::new(MockOsBackend::new());
        let mgr = HotkeyManager::new(backend);
        let noop: HookHotkeyCallback = Arc::new(|| {});

        for spec in &NAMED_GLOBAL_HOTKEY_CATALOG {
            let def = if spec.default_shortcut.is_empty() {
                HotkeyDef::default()
            } else {
                HotkeyDef::from_str_def(spec.default_shortcut).unwrap()
            };
            mgr.register_hotkey(spec.name, def, Arc::clone(&noop), spec.prefer_hook, false);
        }
        mgr.register_hotkey(
            "Quick Region Capture region-1",
            HotkeyDef::from_str_def("Ctrl+Alt+1").unwrap(),
            noop,
            false,
            false,
        );

        assert!(mgr.snapshot_entry("Screenshot").unwrap().registered);
        assert!(mgr.snapshot_entry("Quick Region Capture region-1").unwrap().registered);
        assert!(mgr.snapshot_entry("Record").unwrap().registered);
        assert!(mgr.snapshot_entry("Pin Paste").unwrap().registered);
        assert!(mgr.snapshot_entry("OCR").unwrap().registered);

        let store = ConfigStore::new();
        // 关闭 screenshot，保留 recording / pin / ocr
        store.set_value(FEATURE_SCREENSHOT_ENABLED_POINTER, serde_json::json!(false)).unwrap();
        store.set_value(FEATURE_RECORDING_ENABLED_POINTER, serde_json::json!(true)).unwrap();
        store.set_value(FEATURE_PIN_ENABLED_POINTER, serde_json::json!(true)).unwrap();
        store.set_value(OCR_ENABLED_POINTER, serde_json::json!(true)).unwrap();
        mgr.sync_r31_feature_switches_from_config(&store);

        assert!(!mgr.snapshot_entry("Screenshot").unwrap().registered);
        assert!(!mgr.snapshot_entry("Repeat Last Capture").unwrap().registered);
        assert!(!mgr.snapshot_entry("Quick Region Capture region-1").unwrap().registered);
        assert!(mgr.snapshot_entry("Record").unwrap().registered);
        assert!(mgr.snapshot_entry("Pin Paste").unwrap().registered);
        assert!(mgr.snapshot_entry("OCR").unwrap().registered);

        // 关闭 ocr 仅卸下 OCR
        store.set_value(OCR_ENABLED_POINTER, serde_json::json!(false)).unwrap();
        mgr.sync_r31_feature_switches_from_config(&store);
        assert!(!mgr.snapshot_entry("OCR").unwrap().registered);
        assert!(mgr.snapshot_entry("Pin Paste").unwrap().registered);

        // 重新打开 screenshot -> 即时恢复
        store.set_value(FEATURE_SCREENSHOT_ENABLED_POINTER, serde_json::json!(true)).unwrap();
        mgr.sync_r31_feature_switches_from_config(&store);
        assert!(mgr.snapshot_entry("Screenshot").unwrap().registered);
        assert!(mgr.snapshot_entry("Quick Region Capture region-1").unwrap().registered);

        // 3. 验证 gesture / search 插件启停联动 Pause Gestures / Toggle Search / Search In Current Folder / Takeover Win+S Search
        assert!(mgr.snapshot_entry("Pause Gestures").unwrap().registered);
        assert!(mgr.snapshot_entry("Toggle Search").unwrap().registered);
        store.set_value("/gesture/enabled", serde_json::json!(false)).unwrap();
        store.set_value("/search/enabled", serde_json::json!(false)).unwrap();
        mgr.sync_policies_from_config(&store);
        assert!(!mgr.snapshot_entry("Pause Gestures").unwrap().feature_enabled);
        assert!(!mgr.snapshot_entry("Pause Gestures").unwrap().registered);
        assert!(!mgr.snapshot_entry("Toggle Search").unwrap().feature_enabled);
        assert!(!mgr.snapshot_entry("Toggle Search").unwrap().registered);
        assert!(!mgr.snapshot_entry("Search In Current Folder").unwrap().feature_enabled);
        assert!(!mgr.snapshot_entry("Takeover Win+S Search").unwrap().feature_enabled);

        store.set_value("/gesture/enabled", serde_json::json!(true)).unwrap();
        store.set_value("/search/enabled", serde_json::json!(true)).unwrap();
        mgr.sync_policies_from_config(&store);
        assert!(mgr.snapshot_entry("Pause Gestures").unwrap().feature_enabled);
        assert!(mgr.snapshot_entry("Pause Gestures").unwrap().registered);
        assert!(mgr.snapshot_entry("Toggle Search").unwrap().feature_enabled);
        assert!(mgr.snapshot_entry("Toggle Search").unwrap().registered);
        assert!(mgr.snapshot_entry("Search In Current Folder").unwrap().feature_enabled);
        assert!(mgr.snapshot_entry("Takeover Win+S Search").unwrap().feature_enabled);
    }

    #[test]
    fn cross_thread_backend_dispatch_never_ab_ba_deadlocks_with_handle_wm_hotkey() {
        use std::sync::mpsc;
        use std::sync::{Condvar, Mutex as StdMutex};

        enum OwnerMsg {
            Run(HotkeyDispatchTask),
            Quit,
        }

        struct DispatchingMockBackend {
            tx: mpsc::Sender<OwnerMsg>,
            owner_tid: std::sync::atomic::AtomicU64,
            bound: StdMutex<HashSet<i32>>,
        }

        impl DispatchingMockBackend {
            fn sync_on_owner<R: Send + 'static, F: FnOnce() -> R + Send + 'static>(
                &self,
                f: F,
            ) -> R {
                let pair = Arc::new((StdMutex::new(None), Condvar::new()));
                let pair_c = Arc::clone(&pair);
                self.tx
                    .send(OwnerMsg::Run(Box::new(move || {
                        let res = f();
                        let (lk, cv) = &*pair_c;
                        *lk.lock().unwrap() = Some(res);
                        cv.notify_one();
                    })))
                    .unwrap();
                let (lk, cv) = &*pair;
                let mut g = lk.lock().unwrap();
                while g.is_none() {
                    g = cv.wait(g).unwrap();
                }
                g.take().unwrap()
            }
        }

        impl OsHotkeyBackend for DispatchingMockBackend {
            fn register_os_hotkey(&self, id: i32, _def: &HotkeyDef) -> bool {
                let expected_tid = self.owner_tid.load(Ordering::Acquire);
                self.sync_on_owner(move || {
                    let cur = unsafe { GetCurrentThreadId() } as u64;
                    assert_eq!(cur, expected_tid);
                    true
                }) && {
                    self.bound.lock().unwrap().insert(id);
                    true
                }
            }

            fn unregister_os_hotkey(&self, id: i32) {
                self.sync_on_owner(|| {});
                self.bound.lock().unwrap().remove(&id);
            }

            fn probe_external_occupied(&self, _def: &HotkeyDef) -> bool {
                self.sync_on_owner(|| false)
            }

            fn register_hook_hotkey(
                &self,
                _id: i32,
                _def: HotkeyDef,
                _name: &str,
                _callback: HookHotkeyCallback,
                _high_priority: bool,
                _allow_during_fullscreen: bool,
            ) {
            }

            fn set_hook_allow_during_fullscreen(&self, _id: i32, _allow: bool) {}
            fn unregister_hook_hotkey(&self, _id: i32) {}
            fn set_hook_paused(&self, _paused: bool) {}
            fn set_hook_fullscreen_suspended(&self, _suspended: bool) {}
            fn set_hook_remote_suspended(&self, _suspended: bool) {}
        }

        let (tx, rx) = mpsc::channel::<OwnerMsg>();
        let tx_quit = tx.clone();
        let backend = Arc::new(DispatchingMockBackend {
            tx,
            owner_tid: std::sync::atomic::AtomicU64::new(0),
            bound: StdMutex::new(HashSet::new()),
        });
        let mgr = Arc::new(HotkeyManager::new(backend.clone()));

        let ready = Arc::new((StdMutex::new(false), Condvar::new()));
        let ready_c = Arc::clone(&ready);
        let mgr_owner = Arc::clone(&mgr);
        let backend_owner = Arc::clone(&backend);

        // 模拟主消息循环线程：在处理每条跨线程热键派发任务前先锁 ManagerState（handle_wm_hotkey / snapshot_all）
        let owner_handle = std::thread::spawn(move || {
            let tid = unsafe { GetCurrentThreadId() } as u64;
            backend_owner.owner_tid.store(tid, Ordering::Release);
            {
                let (lk, cv) = &*ready_c;
                *lk.lock().unwrap() = true;
                cv.notify_one();
            }
            while let Ok(msg) = rx.recv() {
                match msg {
                    OwnerMsg::Run(task) => {
                        let _ = mgr_owner.handle_wm_hotkey(1);
                        let _ = mgr_owner.snapshot_all();
                        task();
                    }
                    OwnerMsg::Quit => break,
                }
            }
        });

        {
            let (lk, cv) = &*ready;
            let mut g = lk.lock().unwrap();
            while !*g {
                g = cv.wait(g).unwrap();
            }
        }

        let hit = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let hit_c = Arc::clone(&hit);
        let cb: HookHotkeyCallback = Arc::new(move || {
            hit_c.fetch_add(1, Ordering::SeqCst);
        });

        // 后台线程高频注册/重绑/暂停/恢复/对账/冲突检测，均需跨线程同步等待 owner_thread，严禁 AB-BA 死锁
        let mgr_bg = Arc::clone(&mgr);
        let bg = std::thread::spawn(move || {
            assert!(mgr_bg.register_hotkey(
                "Screenshot",
                HotkeyDef::from_str_def("Ctrl+Alt+A").unwrap(),
                cb,
                false,
                false
            ));
            for i in 0..20 {
                let chord = if i % 2 == 0 {
                    "Ctrl+Alt+B"
                } else {
                    "Ctrl+Alt+A"
                };
                assert!(mgr_bg.rebind_hotkey(
                    "Screenshot",
                    HotkeyDef::from_str_def(chord).unwrap(),
                    false
                ));
                let _ = mgr_bg.set_paused(true);
                let _ = mgr_bg.set_paused(false);
                let _ = mgr_bg.reconcile_all("stress", false);
                let _ = mgr_bg.check_conflict(
                    &HotkeyDef::from_str_def("Ctrl+Alt+Z").unwrap(),
                    "Screenshot",
                    ShortcutScope::Global,
                    false,
                );
            }
            mgr_bg.unregister_hotkey("Screenshot");
        });

        bg.join().unwrap();
        let _ = tx_quit.send(OwnerMsg::Quit);
        owner_handle.join().unwrap();
    }

    #[test]
    fn win32_hotkey_backend_with_thread_dispatcher_routes_cross_thread_and_records_error() {
        use std::sync::mpsc;
        use std::sync::{Condvar, Mutex as StdMutex};
        use windows::Win32::System::LibraryLoader::GetModuleHandleW;
        use windows::Win32::UI::WindowsAndMessaging::{
            CreateWindowExW, DestroyWindow, HWND_MESSAGE, WINDOW_EX_STYLE, WS_OVERLAPPED,
        };
        use windows::core::PCWSTR;

        let (tx, rx) = mpsc::channel::<HotkeyDispatchTask>();
        let hwnd_slot = Arc::new((StdMutex::new(None::<(isize, u32)>), Condvar::new()));
        let hwnd_slot_c = Arc::clone(&hwnd_slot);

        let owner_thread = std::thread::spawn(move || unsafe {
            let hinst = GetModuleHandleW(PCWSTR::null()).unwrap();
            let class_w: Vec<u16> = "STATIC\0".encode_utf16().collect();
            let hwnd = CreateWindowExW(
                WINDOW_EX_STYLE(0),
                PCWSTR(class_w.as_ptr()),
                PCWSTR::null(),
                WS_OVERLAPPED,
                0,
                0,
                0,
                0,
                Some(HWND_MESSAGE),
                None,
                Some(hinst.into()),
                None,
            )
            .expect("create message-only window");
            let tid = GetCurrentThreadId();
            {
                let (lk, cv) = &*hwnd_slot_c;
                *lk.lock().unwrap() = Some((hwnd.0 as isize, tid));
                cv.notify_one();
            }
            while let Ok(task) = rx.recv() {
                task();
            }
            let _ = DestroyWindow(hwnd);
        });

        let (hwnd_raw, owner_tid) = {
            let (lk, cv) = &*hwnd_slot;
            let mut g = lk.lock().unwrap();
            while g.is_none() {
                g = cv.wait(g).unwrap();
            }
            g.take().unwrap()
        };

        let dispatch_count = Arc::new(std::sync::atomic::AtomicUsize::new(0));
        let dc = Arc::clone(&dispatch_count);
        let dispatcher: HotkeyThreadDispatcher = Arc::new(move |task| {
            dc.fetch_add(1, Ordering::SeqCst);
            let pair = Arc::new((StdMutex::new(false), Condvar::new()));
            let pair_c = Arc::clone(&pair);
            if tx
                .send(Box::new(move || {
                    task();
                    let (lk, cv) = &*pair_c;
                    *lk.lock().unwrap() = true;
                    cv.notify_one();
                }))
                .is_err()
            {
                return false;
            }
            let (lk, cv) = &*pair;
            let mut g = lk.lock().unwrap();
            while !*g {
                g = cv.wait(g).unwrap();
            }
            true
        });

        let hook = Arc::new(KeyboardHookEngine::default());
        let backend = Win32HotkeyBackend::with_thread_dispatcher(
            HWND(hwnd_raw as *mut core::ffi::c_void),
            hook,
            dispatcher,
        );
        assert_eq!(backend.owner_tid(), owner_tid);
        assert_ne!(owner_tid, unsafe { GetCurrentThreadId() });

        // 从非窗口创建线程调用 register_os_hotkey / unregister_os_hotkey 必须派发至 owner_tid，0 1408 错误
        let def = HotkeyDef::from_str_def("Ctrl+Alt+Shift+F11").unwrap();
        let ok = backend.register_os_hotkey(901, &def);
        if ok {
            assert_eq!(backend.last_os_error(), 0);
            backend.unregister_os_hotkey(901);
            assert!(dispatch_count.load(Ordering::SeqCst) >= 2);
        } else {
            // 若机器上该热键恰好被占用，也必须是 1409 而绝非 1408 跨线程窗口错误
            assert_ne!(backend.last_os_error(), 1408);
            assert!(dispatch_count.load(Ordering::SeqCst) >= 1);
        }

        drop(backend);
        owner_thread.join().unwrap();
    }
}
