//! P1 运行期底座同步桥接与辅助装配 (`runtime_wiring_sync.rs`)。
//!
//! 从 `runtime_wiring.rs` 与 `composition.rs` 高内聚拆出，保持双文件严格 `<= 2200` 行：
//! 1. `DomainSyncScheduler`：`P0-G1` `ConfigDomainSyncBridge::start` 防抖合并调度（动态读取 `bound_hwnd_raw()`，绝不捕获初始 0 句柄）；
//! 2. `build_overlays_module_with_bridges`：`P0-A1/A2` `OverlaysFeatureModule` 持久化、启动水合与 P3 `OverlayHost` 同步驱动；
//! 3. `attach_translate_settings_sync_callback`：`P0-23` `TranslateService` 变更回调与跨进程广播；
//! 4. `sync_ocr_settings_to_overlay` & `sync_quicklook_unified_config`：`P0-21` / `P0-25` 运行期同步与默认对齐。

use std::sync::atomic::{AtomicBool, Ordering};
use std::sync::{Arc, Condvar, Mutex, Weak};
use std::thread::{self, JoinHandle};
use std::time::Duration;

use serde_json::{Value, json};
use t3k_config::{ConfigDomainSyncBridge, ConfigStore, constants::WILDCARD_NOTIFICATION_KEY};
use t3k_ipc::{HostEnvelope, OutboundPriority};
use t3k_overlays::OverlaysFeatureModule;
use t3k_overlays::module::{AnnotatorHostIpcFn, OverlaySettingsPersistFn, SpotlightHostIpcFn};
use t3k_translate::TranslateService;

use crate::managed_registry::ResidentRole;
use super::{P1RuntimeCoordinator, monotonic_ms};

const DOMAIN_SYNC_DEBOUNCE: Duration = Duration::from_millis(35);

std::thread_local! {
    static SUPPRESS_OVERLAYS_MODEL_SYNC: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static SUPPRESS_QUICKLOOK_UNIFY_ECHO: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
    static SUPPRESS_TRAY_SYNC_ECHO: std::cell::Cell<bool> = const { std::cell::Cell::new(false) };
}

struct ScopedTrayEchoSuppress(bool);

impl ScopedTrayEchoSuppress {
    fn enter() -> Self {
        let prev = SUPPRESS_TRAY_SYNC_ECHO.with(|flag| {
            let old = flag.get();
            flag.set(true);
            old
        });
        Self(prev)
    }
}

impl Drop for ScopedTrayEchoSuppress {
    fn drop(&mut self) {
        SUPPRESS_TRAY_SYNC_ECHO.with(|flag| flag.set(self.0));
    }
}

#[inline]
fn is_tray_sync_echo_suppressed() -> bool {
    SUPPRESS_TRAY_SYNC_ECHO.with(std::cell::Cell::get)
}

struct ScopedOverlaysSyncSuppress(bool);

impl ScopedOverlaysSyncSuppress {
    fn enter() -> Self {
        let prev = SUPPRESS_OVERLAYS_MODEL_SYNC.with(|flag| {
            let old = flag.get();
            flag.set(true);
            old
        });
        Self(prev)
    }
}

impl Drop for ScopedOverlaysSyncSuppress {
    fn drop(&mut self) {
        SUPPRESS_OVERLAYS_MODEL_SYNC.with(|flag| flag.set(self.0));
    }
}

#[inline]
pub(crate) fn is_overlays_sync_suppressed() -> bool {
    SUPPRESS_OVERLAYS_MODEL_SYNC.with(std::cell::Cell::get)
}

struct ScopedQuickLookEchoSuppress;

impl ScopedQuickLookEchoSuppress {
    fn try_enter() -> Option<Self> {
        SUPPRESS_QUICKLOOK_UNIFY_ECHO.with(|flag| {
            if !flag.get() {
                flag.set(true);
                Some(Self)
            } else {
                None
            }
        })
    }
}

impl Drop for ScopedQuickLookEchoSuppress {
    fn drop(&mut self) {
        SUPPRESS_QUICKLOOK_UNIFY_ECHO.with(|flag| flag.set(false));
    }
}

/// 线程安全脏域同步合并调度器（懒启动防抖工作线程，进程/协调器退场时确定性 join）。
pub(crate) struct DomainSyncScheduler {
    coord: Weak<P1RuntimeCoordinator>,
    domain_sync: Weak<ConfigDomainSyncBridge>,
    pending: Mutex<bool>,
    cv: Condvar,
    stopped: AtomicBool,
    worker: Mutex<Option<JoinHandle<()>>>,
}

impl DomainSyncScheduler {
    pub(crate) fn new(
        coord: Weak<P1RuntimeCoordinator>,
        domain_sync: Weak<ConfigDomainSyncBridge>,
    ) -> Self {
        Self {
            coord,
            domain_sync,
            pending: Mutex::new(false),
            cv: Condvar::new(),
            stopped: AtomicBool::new(false),
            worker: Mutex::new(None),
        }
    }

    pub(crate) fn schedule(self: &Arc<Self>) {
        if self.stopped.load(Ordering::Acquire) {
            return;
        }
        if let Some(coord) = self.coord.upgrade()
            && coord.is_shutting_down_atomic()
        {
            return;
        }
        self.ensure_worker_started();
        {
            let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            *p = true;
        }
        self.cv.notify_one();
    }

    fn ensure_worker_started(self: &Arc<Self>) {
        if self.stopped.load(Ordering::Acquire) {
            return;
        }
        let mut slot = self.worker.lock().unwrap_or_else(|e| e.into_inner());
        if slot.is_some() || self.stopped.load(Ordering::Acquire) {
            return;
        }
        let this = Arc::clone(self);
        if let Ok(jh) = thread::Builder::new()
            .name("t3k-domain-sync".to_string())
            .spawn(move || this.worker_loop())
        {
            *slot = Some(jh);
        }
    }

    fn worker_loop(self: Arc<Self>) {
        loop {
            {
                let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
                while !*p && !self.stopped.load(Ordering::Acquire) {
                    p = self.cv.wait(p).unwrap_or_else(|e| e.into_inner());
                }
                if self.stopped.load(Ordering::Acquire) {
                    break;
                }
            }

            // 35ms 短合并防抖窗口（可被 stop 提前唤醒退出）
            {
                let p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
                let (_g, _) = self
                    .cv
                    .wait_timeout_while(p, DOMAIN_SYNC_DEBOUNCE, |_| {
                        !self.stopped.load(Ordering::Acquire)
                    })
                    .unwrap_or_else(|e| e.into_inner());
            }

            if self.stopped.load(Ordering::Acquire) {
                break;
            }
            {
                let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
                *p = false;
            }

            let Some(coord) = self.coord.upgrade() else {
                break;
            };
            if coord.is_shutting_down_atomic() {
                break;
            }
            // 动态读取 bound_hwnd_raw()（绝不静态缓存初始化期 0 句柄）
            let _bound_hwnd = coord.bound_hwnd_raw();
            if let Some(ds) = self.domain_sync.upgrade() {
                ds.flush_pending();
            }
        }
    }

    pub(crate) fn stop(&self) {
        self.stopped.store(true, Ordering::Release);
        {
            let mut p = self.pending.lock().unwrap_or_else(|e| e.into_inner());
            *p = false;
        }
        self.cv.notify_all();
        let handle = self.worker.lock().unwrap_or_else(|e| e.into_inner()).take();
        if let Some(h) = handle {
            let _ = h.join();
        }
    }
}

/// 统一装配 `ConfigDomainSyncBridge` 与 `TranslateService` 变更同步回调 (`P0-G1` & `P0-23`)。
pub(crate) fn attach_foundation_sync_bridges(
    domain_sync: &Arc<ConfigDomainSyncBridge>,
    translate_svc: &Arc<TranslateService>,
    coord: &Arc<P1RuntimeCoordinator>,
) {
    attach_domain_sync_bridge(domain_sync, coord);
    attach_translate_settings_sync_callback(translate_svc, domain_sync, coord);
}

/// 绑定 `ConfigDomainSyncBridge` 到宿主调度器与 P2 `GpuiHost` 消费者通道 (`P0-G1`)。
pub(crate) fn attach_domain_sync_bridge(
    domain_sync: &Arc<ConfigDomainSyncBridge>,
    coord: &Arc<P1RuntimeCoordinator>,
) {
    coord.set_domain_sync(Arc::clone(domain_sync));
    let scheduler = Arc::new(DomainSyncScheduler::new(
        Arc::downgrade(coord),
        Arc::downgrade(domain_sync),
    ));
    coord.set_domain_sync_scheduler(Arc::clone(&scheduler));

    let sched_c = Arc::clone(&scheduler);
    let c_sched = Arc::downgrade(coord);
    let reg_active = Arc::clone(coord.registry());
    let reg_emit = Arc::clone(coord.registry());

    domain_sync.start(
        move || {
            if let Some(c) = c_sched.upgrade() {
                let _hwnd = c.bound_hwnd_raw();
                if !c.is_shutting_down_atomic() {
                    sched_c.schedule();
                }
            }
        },
        move || reg_active.resident_pid(ResidentRole::GpuiHost).is_some(),
        move |domains| {
            if domains.is_empty() || reg_emit.resident_pid(ResidentRole::GpuiHost).is_none() {
                return;
            }
            let _ = reg_emit.send_resident_envelope(
                ResidentRole::GpuiHost,
                &HostEnvelope::event(
                    "settings",
                    "settings:domainsInvalidated",
                    json!({ "domains": domains }),
                ),
                OutboundPriority::Normal,
            );
        },
    );
}

/// 组装带真实持久化、配置热同步与 P3 `OverlayHost` 驱动桥的 `OverlaysFeatureModule` (`P0-A1/A2`)。
pub(crate) fn build_overlays_module_with_bridges(
    coord: &Arc<P1RuntimeCoordinator>,
    domain_sync: &Arc<ConfigDomainSyncBridge>,
) -> Arc<OverlaysFeatureModule> {
    let cfg_persist = Arc::clone(coord.config_store());
    let sync_persist = Arc::clone(domain_sync);
    let c_persist = Arc::downgrade(coord);
    let on_settings_persisted: OverlaySettingsPersistFn = Arc::new(move |section_ptr, patch| {
        let _guard = ScopedOverlaysSyncSuppress::enter();
        let wrapped = match section_ptr {
            "/spotlight" => json!({ "spotlight": patch }),
            "/screenAnnotator" => json!({ "screenAnnotator": patch }),
            _ => return,
        };
        let _ = cfg_persist.merge_patch(&wrapped, section_ptr);
        sync_persist.on_config_key_changed(section_ptr);
        sync_persist.flush_pending();
        if let Some(c) = c_persist.upgrade() {
            c.sync_overlay_tool_settings_from_config();
        }
    });

    let c_sp = Arc::downgrade(coord);
    let on_spotlight_ipc: SpotlightHostIpcFn = Arc::new(move |action, payload| {
        let Some(c) = c_sp.upgrade() else {
            return;
        };
        let reg = c.registry();
        let br = c.bridge();
        match action {
            "SpotlightShow" => {
                if !c.is_probe_mode() && reg.resident_pid(ResidentRole::OverlayHost).is_none() {
                    let _ = reg.ensure_resident(
                        ResidentRole::OverlayHost,
                        Some(Arc::clone(br)),
                        None,
                        false,
                        monotonic_ms(),
                    );
                }
                if reg.resident_pid(ResidentRole::OverlayHost).is_some() {
                    let _ = reg.grant_foreground_if_needed(ResidentRole::OverlayHost, false);
                    let mut merged = c
                        .config_store()
                        .get_value("/spotlight")
                        .filter(|v| v.is_object())
                        .unwrap_or_else(|| json!({}));
                    if let (Some(base), Some(p)) = (merged.as_object_mut(), payload.as_object()) {
                        for (k, v) in p {
                            base.insert(k.clone(), v.clone());
                        }
                    }
                    let _ = reg.send_resident_envelope(
                        ResidentRole::OverlayHost,
                        &HostEnvelope::cmd("spotlight", "show", merged),
                        OutboundPriority::ControlHigh,
                    );
                }
            }
            "SpotlightHide" => {
                if reg.resident_pid(ResidentRole::OverlayHost).is_some() {
                    let _ = reg.send_resident_envelope(
                        ResidentRole::OverlayHost,
                        &HostEnvelope::cmd("spotlight", "hide", payload.clone()),
                        OutboundPriority::ControlHigh,
                    );
                }
            }
            "SpotlightUpdateSettings" => {
                c.sync_overlay_tool_settings_from_config();
                if reg.resident_pid(ResidentRole::OverlayHost).is_some() {
                    let _ = reg.send_resident_envelope(
                        ResidentRole::OverlayHost,
                        &HostEnvelope::cmd("spotlight", "updateSettings", payload.clone()),
                        OutboundPriority::ControlHigh,
                    );
                }
            }
            _ => {}
        }
    });

    let c_an = Arc::downgrade(coord);
    let on_annotator_ipc: AnnotatorHostIpcFn = Arc::new(move |action, payload| {
        let Some(c) = c_an.upgrade() else {
            return;
        };
        let reg = c.registry();
        let br = c.bridge();
        match action {
            "AnnotatorToggle" => {
                if !c.is_probe_mode() && reg.resident_pid(ResidentRole::OverlayHost).is_none() {
                    let _ = reg.ensure_resident(
                        ResidentRole::OverlayHost,
                        Some(Arc::clone(br)),
                        None,
                        false,
                        monotonic_ms(),
                    );
                }
                if reg.resident_pid(ResidentRole::OverlayHost).is_some() {
                    let _ = reg.grant_foreground_if_needed(ResidentRole::OverlayHost, false);
                    let mut out = payload.clone();
                    if let Some(an_cfg) = c.config_store().get_value("/screenAnnotator")
                        && let Some(obj) = out.as_object_mut()
                    {
                        obj.entry("annotatorSettings".to_string()).or_insert(an_cfg);
                    }
                    let _ = reg.send_resident_envelope(
                        ResidentRole::OverlayHost,
                        &HostEnvelope::cmd("screenAnnotator", "toggle", out),
                        OutboundPriority::ControlHigh,
                    );
                }
            }
            "AnnotatorUpdateSettings" => {
                c.sync_overlay_tool_settings_from_config();
                if reg.resident_pid(ResidentRole::OverlayHost).is_some() {
                    let _ = reg.send_resident_envelope(
                        ResidentRole::OverlayHost,
                        &HostEnvelope::cmd("screenAnnotator", "updateSettings", payload.clone()),
                        OutboundPriority::ControlHigh,
                    );
                }
            }
            _ => {}
        }
    });

    let module = Arc::new(OverlaysFeatureModule::new().with_host_bridges(
        Some(on_settings_persisted),
        Some(on_spotlight_ipc),
        Some(on_annotator_ipc),
    ));
    module.sync_from_config_store(coord.config_store());
    coord.set_overlays_module(Arc::clone(&module));
    module
}

/// 挂载 `TranslateService::set_settings_changed_callback` (`P0-23`)，驱动 `domain_sync` 与 P2/P3 实时热同步。
pub(crate) fn attach_translate_settings_sync_callback(
    translate_svc: &Arc<TranslateService>,
    domain_sync: &Arc<ConfigDomainSyncBridge>,
    coord: &Arc<P1RuntimeCoordinator>,
) {
    let sync_tr = Arc::clone(domain_sync);
    let reg_tr = Arc::clone(coord.registry());
    translate_svc.set_settings_changed_callback(Arc::new(move |settings| {
        sync_tr.on_config_key_changed("/translate");
        sync_tr.flush_pending();
        if reg_tr.resident_pid(ResidentRole::GpuiHost).is_some() {
            let _ = reg_tr.send_resident_envelope(
                ResidentRole::GpuiHost,
                &HostEnvelope::event(
                    "translate",
                    "translate:settingsChanged",
                    settings.clone(),
                ),
                OutboundPriority::Normal,
            );
        }
        if reg_tr.resident_pid(ResidentRole::OverlayHost).is_some() {
            let _ = reg_tr.send_resident_envelope(
                ResidentRole::OverlayHost,
                &HostEnvelope::cmd("translate", "updateSettings", settings.clone()),
                OutboundPriority::Normal,
            );
        }
    }));
}

/// 同步脱敏后的 `/ocr` 运行期配置至活跃 P3 `OverlayHost` (`P0-21`)，严禁透传明文或 DPAPI 密钥字段。
pub(crate) fn sync_ocr_settings_to_overlay(coord: &P1RuntimeCoordinator) {
    if coord
        .registry()
        .resident_pid(ResidentRole::OverlayHost)
        .is_none()
    {
        return;
    }
    let Some(Value::Object(mut obj)) = coord.config_store().get_value("/ocr") else {
        return;
    };
    let has_vlm_key = obj
        .get("customVlmApiKeyEnc")
        .and_then(Value::as_str)
        .is_some_and(|s| !s.trim().is_empty())
        || obj
            .get("customVlmApiKey")
            .and_then(Value::as_str)
            .is_some_and(|s| !s.trim().is_empty());
    obj.remove("customVlmApiKey");
    obj.remove("customVlmApiKeyEnc");
    obj.insert("hasCustomVlmApiKey".to_string(), json!(has_vlm_key));
    let _ = coord.registry().send_resident_envelope(
        ResidentRole::OverlayHost,
        &HostEnvelope::cmd("ocr", "updateSettings", Value::Object(obj)),
        OutboundPriority::Normal,
    );
}

/// 统一 `/quicklook`（小写）、`/quickLook`（历史兼容）与 `/plugins/quick_look/enabled` 默认 `true` (`P0-25`)。
pub(crate) fn sync_quicklook_unified_config(cfg: &ConfigStore, changed_key: Option<&str>) {
    let Some(_guard) = ScopedQuickLookEchoSuppress::try_enter() else {
        return;
    };

    let set_if_diff = |ptr: &str, val: Value| {
        if cfg.get_value(ptr).as_ref() != Some(&val) {
            let _ = cfg.set_value(ptr, val);
        }
    };

    match changed_key {
        None | Some(WILDCARD_NOTIFICATION_KEY) => {
            if let Some(Value::Object(legacy_map)) = cfg.get_value("/quickLook") {
                for (k, v) in legacy_map {
                    let dst_ptr = format!("/quicklook/{k}");
                    if cfg.get_value(&dst_ptr).is_none() {
                        let _ = cfg.set_value(&dst_ptr, v);
                    }
                }
            }
            let effective_enabled = cfg
                .get_value("/plugins/quick_look/enabled")
                .and_then(|v| v.as_bool())
                .or_else(|| {
                    cfg.get_value("/plugins/quicklook/enabled")
                        .and_then(|v| v.as_bool())
                })
                .or_else(|| cfg.get_value("/quicklook/enabled").and_then(|v| v.as_bool()))
                .or_else(|| cfg.get_value("/quickLook/enabled").and_then(|v| v.as_bool()))
                .unwrap_or(true);
            set_if_diff("/quicklook/enabled", json!(effective_enabled));
            set_if_diff("/plugins/quick_look/enabled", json!(effective_enabled));
            set_if_diff("/plugins/quicklook/enabled", json!(effective_enabled));
        }
        Some(k)
            if matches!(
                k,
                "/plugins/quick_look/enabled"
                    | "/plugins/quicklook/enabled"
                    | "/quicklook/enabled"
                    | "/quickLook/enabled"
            ) =>
        {
            if let Some(b) = cfg.get_value(k).and_then(|v| v.as_bool()) {
                set_if_diff("/quicklook/enabled", json!(b));
                set_if_diff("/plugins/quick_look/enabled", json!(b));
                set_if_diff("/plugins/quicklook/enabled", json!(b));
                if cfg.get_value("/quickLook").is_some() {
                    set_if_diff("/quickLook/enabled", json!(b));
                }
            }
        }
        Some(k) if k == "/quickLook" || k.starts_with("/quickLook/") => {
            if let Some(Value::Object(legacy_map)) = cfg.get_value("/quickLook") {
                for (sub_k, v) in legacy_map {
                    set_if_diff(&format!("/quicklook/{sub_k}"), v);
                }
            }
            if let Some(b) = cfg
                .get_value("/quickLook/enabled")
                .and_then(|v| v.as_bool())
            {
                set_if_diff("/quicklook/enabled", json!(b));
                set_if_diff("/plugins/quick_look/enabled", json!(b));
                set_if_diff("/plugins/quicklook/enabled", json!(b));
            }
        }
        Some(k) if k == "/quicklook" || k.starts_with("/quicklook/") => {
            if let Some(b) = cfg
                .get_value("/quicklook/enabled")
                .and_then(|v| v.as_bool())
            {
                set_if_diff("/plugins/quick_look/enabled", json!(b));
                set_if_diff("/plugins/quicklook/enabled", json!(b));
                if cfg.get_value("/quickLook").is_some() {
                    set_if_diff("/quickLook/enabled", json!(b));
                }
            }
        }
        _ => {}
    }
}

/// 统一 `ConfigStore::on_change` 全域热同步分发器（从 `runtime_wiring.rs` 拆出控体积）。
pub(crate) fn handle_config_store_changed(c_watch: &Arc<P1RuntimeCoordinator>, key: &str) {
    if key == WILDCARD_NOTIFICATION_KEY
        || key == "/features"
        || key.starts_with("/features/")
        || key == "/ocr"
        || key.starts_with("/ocr/")
        || key == "/plugins/ocr/enabled"
        || key.starts_with("/hotkeys/")
        || key.starts_with("/plugins/capture")
    {
        c_watch.sync_hotkeys_from_config();
    }
    if key == WILDCARD_NOTIFICATION_KEY
        || key.starts_with("/hotkeys/")
        || key == "/actions"
        || key.starts_with("/actions/")
        || key == "/workflows"
        || key.starts_with("/workflows/")
    {
        crate::runtime_inbound::sync_workflow_hotkeys_from_config(c_watch);
    }
    if key == WILDCARD_NOTIFICATION_KEY || key == "/ocr" || key.starts_with("/ocr/") {
        sync_ocr_settings_to_overlay(c_watch);
    }
    if key == WILDCARD_NOTIFICATION_KEY
        || key == "/quickLook"
        || key.starts_with("/quickLook/")
        || key == "/quicklook"
        || key.starts_with("/quicklook/")
        || key == "/plugins/quick_look/enabled"
        || key == "/plugins/quicklook/enabled"
    {
        sync_quicklook_unified_config(c_watch.config_store(), Some(key));
    }
    if key == WILDCARD_NOTIFICATION_KEY
        || key.starts_with("/gesture")
        || key.starts_with("/hotCorner")
        || key.starts_with("/plugins/gesture")
        || key == "/search/pipeToken"
    {
        c_watch.sync_gesture_keep_warm_from_config();
        if !crate::gesture_runtime::action_dispatch::is_gesture_config_echo_suppressed() {
            crate::runtime_inbound::sync_gesture_and_hotcorner_from_config(c_watch);
        }
        crate::gesture_runtime::action_dispatch::sync_gesture_hook_policy_and_env_flags(
            c_watch.gesture_shared(),
            c_watch.config_store(),
            c_watch.mouse_hook(),
        );
    }
    if key == WILDCARD_NOTIFICATION_KEY || key == "/stats" || key.starts_with("/stats/") {
        super::sync_atomic_stats_from_config_store(c_watch.config_store(), c_watch.stats());
    }
    if key == WILDCARD_NOTIFICATION_KEY || key == "/search/pipeToken" {
        c_watch.sync_search_pipe_token();
    }
    if (key == WILDCARD_NOTIFICATION_KEY || key.starts_with("/dialog"))
        && let Some(h) = c_watch
            .dialog_win32_host_lock()
            .as_ref()
    {
        h.notify_config_changed();
    }
    if key == WILDCARD_NOTIFICATION_KEY
        || key == "/spotlight"
        || key.starts_with("/spotlight/")
        || key == "/plugins/spotlight/enabled"
        || key == "/screenAnnotator"
        || key.starts_with("/screenAnnotator/")
        || key.starts_with("/windowManager")
        || key == "/plugins/window_manager/enabled"
    {
        if !is_overlays_sync_suppressed()
            && (key == WILDCARD_NOTIFICATION_KEY
                || key == "/spotlight"
                || key.starts_with("/spotlight/")
                || key == "/screenAnnotator"
                || key.starts_with("/screenAnnotator/"))
        {
            c_watch.sync_overlays_module_from_config();
        }
        c_watch.sync_overlay_tool_settings_from_config();
        if key == WILDCARD_NOTIFICATION_KEY
            || key.starts_with("/windowManager")
            || key == "/plugins/window_manager/enabled"
        {
            crate::window_manager_ctrl::sync_window_manager_hotkeys(c_watch);
        }
    }
    if key == WILDCARD_NOTIFICATION_KEY
        || key.starts_with("/keyboardRemapper")
        || key == "/plugins/keyboard_remapper/enabled"
    {
        let mut patch = c_watch
            .config_store()
            .get_value("/keyboardRemapper")
            .unwrap_or_else(|| json!({}));
        if key == "/plugins/keyboard_remapper/enabled"
            && let Some(en) = c_watch
                .config_store()
                .get_value(key)
                .and_then(|v| v.as_bool())
            && let Some(obj) = patch.as_object_mut()
        {
            obj.insert("enabled".to_string(), json!(en));
        }
        if patch.is_object() {
            let _ = c_watch.kbd_remapper().update_settings_json(&patch);
        }
    }
    if key == WILDCARD_NOTIFICATION_KEY
        || key.starts_with("/mouseRemapper")
        || key == "/plugins/mouse_remapper/enabled"
    {
        let mut patch = c_watch
            .config_store()
            .get_value("/mouseRemapper")
            .unwrap_or_else(|| json!({}));
        if key == "/plugins/mouse_remapper/enabled"
            && let Some(en) = c_watch
                .config_store()
                .get_value(key)
                .and_then(|v| v.as_bool())
            && let Some(obj) = patch.as_object_mut()
        {
            obj.insert("enabled".to_string(), json!(en));
        }
        if patch.is_object() {
            let _ = c_watch.mouse_remapper().update_settings_json(&patch);
        }
    }
    if key == WILDCARD_NOTIFICATION_KEY
        || key.starts_with("/textExpander")
        || key == "/plugins/text_expander/enabled"
    {
        let mut patch = c_watch
            .config_store()
            .get_value("/textExpander")
            .unwrap_or_else(|| json!({}));
        if key == "/plugins/text_expander/enabled"
            && let Some(en) = c_watch
                .config_store()
                .get_value(key)
                .and_then(|v| v.as_bool())
            && let Some(obj) = patch.as_object_mut()
        {
            obj.insert("enabled".to_string(), json!(en));
        }
        if patch.is_object() {
            let _ = c_watch.text_expander_mgr().sync_settings_from_config(&patch);
        }
    }
    if key == WILDCARD_NOTIFICATION_KEY
        || key.starts_with("/keycast")
        || key == "/plugins/keycast/enabled"
    {
        crate::keycast_bridge::sync_keycast_settings_from_config(c_watch, key);
    }
    if key == WILDCARD_NOTIFICATION_KEY
        || key.starts_with("/remote_boost")
        || key.starts_with("/plugins/remote")
        || key == "/remote/targetClasses"
    {
        crate::runtime_inbound::input_bridges::sync_remote_master_from_config(c_watch);
    }
    if key == WILDCARD_NOTIFICATION_KEY
        || key.starts_with("/clipboard")
        || key == "/plugins/clipboard/enabled"
    {
        c_watch.sync_clipboard_settings_from_config(key);
        c_watch.sync_hotkeys_from_config();
    }
    if key == WILDCARD_NOTIFICATION_KEY
        || key == "/general"
        || key.starts_with("/general/")
        || key == "/network"
        || key.starts_with("/network/")
    {
        if !is_tray_sync_echo_suppressed() {
            c_watch.sync_tray_settings_from_config();
        }
        c_watch.publish_visual_snapshot_and_broadcast();
    }
    if super::should_push_resource_profile_for_config_key(key) {
        if c_watch
            .registry()
            .resident_pid(ResidentRole::GpuiHost)
            .is_some()
        {
            c_watch.push_resource_profile_to_resident(ResidentRole::GpuiHost);
        }
        if c_watch
            .registry()
            .resident_pid(ResidentRole::OverlayHost)
            .is_some()
        {
            c_watch.push_resource_profile_to_resident(ResidentRole::OverlayHost);
        }
    }
}

/// 为 `TrayModule` 绑定真实持久化回调：写入 `/general/tray*` 至 `ConfigStore`，受 GPO 合规门禁守护，
/// 通过线程局部回声抑制防止 `sync_tray_settings_from_config` 反向覆盖，并触发 `domain_sync` (`"general"`)。
pub(crate) fn attach_tray_settings_persist_handler(
    tray_mod: &t3k_tray::TrayModule,
    coord: &Arc<P1RuntimeCoordinator>,
    domain_sync: &Arc<ConfigDomainSyncBridge>,
    compliance: Arc<crate::compliance_guard::ComplianceGuard>,
) {
    let cfg = Arc::clone(coord.config_store());
    let sync = Arc::clone(domain_sync);
    tray_mod.set_settings_persist_handler(Arc::new(move |settings| {
        let patch = json!({
            "general": {
                "trayLeftClickAction": settings.left_click_action.as_str(),
                "trayLeftClickFeature": settings.left_click_feature.as_str(),
                "trayIconTheme": settings.icon_theme,
                "trayTooltipClearDelayMs": settings.tooltip_clear_delay_ms,
            }
        });
        if let Err(err) = compliance.check_merge_patch(&patch) {
            compliance.record_audit("tray.updateSettings", "/general", err.error_code(), "L2");
            return Err(err.to_string());
        }
        {
            let _echo_guard = ScopedTrayEchoSuppress::enter();
            cfg.merge_patch(&patch, "/general")?;
        }
        sync.on_config_key_changed("/general");
        sync.flush_pending();
        compliance.record_audit("tray.updateSettings", "/general", "ok", "L2");
        Ok(())
    }));
}

#[cfg(test)]
type LanguageBroadcastObserver = Box<dyn FnMut(&P1RuntimeCoordinator, &str, bool)>;

#[cfg(test)]
std::thread_local! {
    static GENERAL_BROADCAST_OBSERVER: std::cell::RefCell<Option<LanguageBroadcastObserver>> =
        std::cell::RefCell::new(None);
}

#[cfg(test)]
pub(crate) fn set_general_broadcast_observer_for_test(hook: Option<LanguageBroadcastObserver>) {
    GENERAL_BROADCAST_OBSERVER.with(|slot| {
        *slot.borrow_mut() = hook;
    });
}

/// 在 `/general` 完成 `merge_patch` 持久化后再向常驻子进程广播语言与外观，避免 `push_clipboard_appearance_to_gpui` 读到旧配置。
pub(crate) fn broadcast_general_language_update(
    coord: &P1RuntimeCoordinator,
    resolved_lang: &str,
    is_rtl: bool,
) {
    #[cfg(test)]
    GENERAL_BROADCAST_OBSERVER.with(|slot| {
        if let Some(cb) = slot.borrow_mut().as_mut() {
            cb(coord, resolved_lang, is_rtl);
        }
    });
    coord.broadcast_language_change_to_residents(resolved_lang, is_rtl);
}

#[cfg(test)]
impl super::P1RuntimeCoordinator {
    pub(crate) fn clear_lua_execute_handler_for_test(&self) {
        *self
            .lua_execute_handler
            .write()
            .unwrap_or_else(|p| p.into_inner()) = None;
    }
}
