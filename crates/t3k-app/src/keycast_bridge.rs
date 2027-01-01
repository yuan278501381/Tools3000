//! P1 按键回显单一事实源协调桥 (`keycast_bridge.rs`)。
//!
//! 集中收口：
//! 1. 启动配置回灌 (`/keycast` + `/plugins/keycast/enabled` + 历史 `/general/keycastEnabled`)；
//! 2. `keycast.updateSettings` / `previewPosition` / `trigger` / `resetDefaults` / `setDockingRegion`
//!    写盘 `config_store` 并广播 P3 `OverlayHost` 与 P2 `GpuiHost`；
//! 3. `Toggle Keycast` 全局热键原子切换 + P3 `Alt+左键` 拖拽坐标回写；
//! 4. 键盘槽 9 权威按键解析（完整 VK 映射、AltGr `ToUnicodeEx` 解码、双修饰键前缀保留、
//!    长按修饰键 OS 自动连发去重）与全屏游戏独占探测（保留 PPT 演示）；
//! 5. 纯鼠标回显模式无锁原子 CAS 后台冷唤醒 P3（零阻塞 `WH_MOUSE_LL` 1000Hz 热路径）。

use std::ffi::c_void;
use std::sync::atomic::{AtomicBool, AtomicU64, Ordering};
use std::sync::{Arc, Mutex, OnceLock};
use std::thread::{self, JoinHandle};

use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_hooks::constants::{
    APP_MOD_MASK_ALT, APP_MOD_MASK_CTRL, APP_MOD_MASK_SHIFT, APP_MOD_MASK_WIN, VK_ADD, VK_APPS,
    VK_BACK, VK_CAPITAL, VK_CONTROL, VK_DECIMAL, VK_DELETE, VK_DIVIDE, VK_DOWN, VK_END, VK_ESCAPE,
    VK_F1, VK_F24, VK_HOME, VK_INSERT, VK_LCONTROL, VK_LEFT, VK_LMENU, VK_LSHIFT, VK_LWIN,
    VK_MEDIA_NEXT_TRACK, VK_MEDIA_PLAY_PAUSE, VK_MEDIA_PREV_TRACK, VK_MEDIA_STOP, VK_MENU,
    VK_MULTIPLY, VK_NEXT, VK_NUMLOCK, VK_NUMPAD0, VK_NUMPAD9, VK_OEM_1, VK_OEM_2, VK_OEM_3,
    VK_OEM_4, VK_OEM_5, VK_OEM_6, VK_OEM_7, VK_OEM_8, VK_OEM_COMMA, VK_OEM_MINUS, VK_OEM_PERIOD,
    VK_OEM_PLUS, VK_PAUSE, VK_PRIOR, VK_RCONTROL, VK_RETURN, VK_RIGHT, VK_RMENU, VK_RSHIFT,
    VK_RWIN, VK_SCROLL, VK_SHIFT, VK_SNAPSHOT, VK_SPACE, VK_SUBTRACT, VK_TAB, VK_UP,
    VK_VOLUME_DOWN, VK_VOLUME_MUTE, VK_VOLUME_UP,
};
use t3k_hooks::{KeyboardHookEvent, SpscRingBuffer, input_context_bits};
use t3k_ipc::{HostEnvelope, MessageBridge, OutboundPriority};
use t3k_keycast::{
    KeycastForegroundContext, KeycastKeyEvent, KeycastModule, KeycastRect, KeycastSettings,
    KeycastStateMachine, PushKeyOutcome, is_allowed_overlay_window_class, normalize_position,
    sanitize_settings,
};

use crate::managed_registry::{ManagedChildRegistry, ResidentRole};
use crate::runtime_wiring::{P1RuntimeCoordinator, monotonic_ms};

const VK_SLEEP: u32 = 0x5F;
const VK_BROWSER_BACK: u32 = 0xA6;
const VK_BROWSER_FORWARD: u32 = 0xA7;
const VK_BROWSER_REFRESH: u32 = 0xA8;
const VK_BROWSER_STOP: u32 = 0xA9;
const VK_BROWSER_SEARCH: u32 = 0xAA;
const VK_BROWSER_FAVORITES: u32 = 0xAB;
const VK_BROWSER_HOME: u32 = 0xAC;
const VK_LAUNCH_MAIL: u32 = 0xB4;
const VK_LAUNCH_MEDIA_SELECT: u32 = 0xB5;
const VK_LAUNCH_APP1: u32 = 0xB6;
const VK_LAUNCH_APP2: u32 = 0xB7;

/// Windows 国际键盘 AltGr 合成左 Ctrl 的经典扩展扫描码 (`0x21D`)。
const ALTGR_SYNTHETIC_LCTRL_SCAN_CODE: u32 = 0x21D;

/// 修饰键按下状态陈旧自愈时间窗（毫秒）。
const MODIFIER_DOWN_STALE_MS: u64 = 1500;

/// 纯鼠标模式冷唤醒 P3 的最小冷却间隔（毫秒）。
const MOUSE_COLD_WAKE_COOLDOWN_MS: u64 = 2000;

/// 修饰键内部位图常量（区分左右侧，专用于过滤 OS 长按自动连发与 AltGr 判定）。
const SIDE_LCTRL: u8 = 0x01;
const SIDE_RCTRL: u8 = 0x02;
const SIDE_LALT: u8 = 0x04;
const SIDE_RALT: u8 = 0x08;
const SIDE_LSHIFT: u8 = 0x10;
const SIDE_RSHIFT: u8 = 0x20;
const SIDE_LWIN: u8 = 0x40;
const SIDE_RWIN: u8 = 0x80;

/// 启动时从 `ConfigStore` 回灌 `KeycastSettings`（老配置缺 `showKeyboard`/`showMouse` 自动默认双开）。
pub fn hydrate_keycast_settings_from_config(cfg: &ConfigStore) -> KeycastSettings {
    let mut settings = KeycastSettings::default();
    if let Some(kc_val) = cfg.get_value("/keycast")
        && kc_val.is_object()
    {
        KeycastModule::apply_patch_to_settings(&mut settings, &kc_val);
    }
    if let Some(legacy_en) = cfg
        .get_value("/general/keycastEnabled")
        .and_then(|v| v.as_bool())
        && cfg.get_value("/keycast/enabled").is_none()
    {
        settings.enabled = legacy_en;
    }
    if let Some(plug_en) = cfg
        .get_value("/plugins/keycast/enabled")
        .and_then(|v| v.as_bool())
    {
        settings.enabled = plug_en;
    }
    sanitize_settings(settings)
}

/// 将完整 `KeycastSettings` 持久化写入 `config_store` 并广播 P3 `OverlayHost` 与 P2 `GpuiHost`。
pub fn persist_and_broadcast_keycast_settings(
    coord: &P1RuntimeCoordinator,
    settings: &KeycastSettings,
    want_preview: bool,
    preview_sample: Option<&str>,
    preview_duration_ms: Option<u64>,
) {
    let sanitized = sanitize_settings(settings.clone());
    let rpc_json = KeycastModule::settings_to_rpc_json(&sanitized);
    let cfg = coord.config_store();
    let prev_enabled = cfg
        .get_value("/plugins/keycast/enabled")
        .and_then(|v| v.as_bool())
        .or_else(|| cfg.get_value("/keycast/enabled").and_then(|v| v.as_bool()));

    let _ = cfg.set_value("/keycast", rpc_json.clone());
    if cfg
        .get_value("/plugins/keycast/enabled")
        .and_then(|v| v.as_bool())
        != Some(sanitized.enabled)
    {
        let _ = cfg.set_value("/plugins/keycast/enabled", json!(sanitized.enabled));
    }
    if cfg
        .get_value("/general/keycastEnabled")
        .and_then(|v| v.as_bool())
        != Some(sanitized.enabled)
    {
        let _ = cfg.set_value("/general/keycastEnabled", json!(sanitized.enabled));
    }
    coord.flush_persisted_config_now();

    coord.sync_keycast_atomic_flags(&sanitized);
    let mut aux = coord.ledger().snapshot().auxiliary_overlays;
    if aux.keycast_active != sanitized.enabled {
        aux.keycast_active = sanitized.enabled;
        coord.ledger().set_auxiliary_state(aux, monotonic_ms());
    }

    let update_env = HostEnvelope::cmd("keycast", "updateSettings", rpc_json.clone());
    if want_preview && sanitized.enabled {
        let preview_payload = json!({
            "position": sanitized.position,
            "offsetX": sanitized.offset_x,
            "offsetY": sanitized.offset_y,
            "hasCustomPosition": sanitized.has_custom_position,
            "sample": preview_sample.unwrap_or(t3k_keycast::constants::DEFAULT_PREVIEW_SAMPLE_COMBO),
            "durationMs": preview_duration_ms.unwrap_or(t3k_keycast::constants::DEFAULT_PREVIEW_DURATION_MS),
            "force": false,
            "showKeyboard": sanitized.show_keyboard,
            "showMouse": sanitized.show_mouse,
        });
        send_to_overlay_with_optional_wake(
            coord,
            vec![
                update_env,
                HostEnvelope::cmd("keycast", "previewPosition", preview_payload),
            ],
            true,
        );
    } else {
        send_to_overlay_with_optional_wake(coord, vec![update_env], false);
    }

    let _ = coord.registry().send_resident_envelope(
        ResidentRole::GpuiHost,
        &HostEnvelope::event("settings", "keycast:configChanged", rpc_json),
        OutboundPriority::Normal,
    );
    if prev_enabled != Some(sanitized.enabled) {
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::GpuiHost,
            &HostEnvelope::event(
                "settings",
                "plugins:changed",
                json!({ "id": "keycast", "enabled": sanitized.enabled }),
            ),
            OutboundPriority::Normal,
        );
    }
}

/// 处理 P3 上行 `keycast.stateChanged`：原子更新内存开关并统一写盘及广播 `keycast:configChanged`。
pub fn handle_keycast_state_changed_from_overlay(
    coord: &P1RuntimeCoordinator,
    enabled: bool,
) {
    let mut next = if let Ok(guard) = coord.keycast_state().lock() {
        guard.settings().clone()
    } else {
        KeycastSettings::default()
    };
    if next.enabled == enabled {
        // 确保 ConfigStore 与 GpuiHost 一致且不重复落盘
        if coord
            .config_store()
            .get_value("/keycast/enabled")
            .and_then(|v| v.as_bool())
            == Some(enabled)
        {
            return;
        }
    }
    next.enabled = enabled;
    if let Ok(mut guard) = coord.keycast_state().lock() {
        guard.update_settings(next.clone());
    }
    persist_and_broadcast_keycast_settings(coord, &next, false, None, None);
}

/// 当 `config_store` 变更 `/keycast*` 或 `/plugins/keycast/enabled` 时同步 P1 状态机与活跃 P3。
pub fn sync_keycast_settings_from_config(coord: &P1RuntimeCoordinator, changed_key: &str) {
    let cfg = coord.config_store();
    let mut next = if let Ok(guard) = coord.keycast_state().lock() {
        guard.settings().clone()
    } else {
        KeycastSettings::default()
    };

    if changed_key == "/plugins/keycast/enabled" {
        if let Some(plug_en) = cfg
            .get_value("/plugins/keycast/enabled")
            .and_then(|v| v.as_bool())
        {
            next.enabled = plug_en;
            if cfg.get_value("/keycast/enabled").and_then(|v| v.as_bool()) != Some(plug_en) {
                let _ = cfg.set_value("/keycast/enabled", json!(plug_en));
            }
            if cfg
                .get_value("/general/keycastEnabled")
                .and_then(|v| v.as_bool())
                != Some(plug_en)
            {
                let _ = cfg.set_value("/general/keycastEnabled", json!(plug_en));
            }
        }
    } else {
        next = hydrate_keycast_settings_from_config(cfg);
        if changed_key.starts_with("/keycast")
            && let Some(kc_en) = cfg.get_value("/keycast/enabled").and_then(|v| v.as_bool())
        {
            next.enabled = kc_en;
            if cfg
                .get_value("/plugins/keycast/enabled")
                .and_then(|v| v.as_bool())
                != Some(kc_en)
            {
                let _ = cfg.set_value("/plugins/keycast/enabled", json!(kc_en));
            }
        }
    }

    let sanitized = sanitize_settings(next);
    let changed = if let Ok(mut guard) = coord.keycast_state().lock() {
        if guard.settings() != &sanitized {
            guard.update_settings(sanitized.clone());
            true
        } else {
            false
        }
    } else {
        false
    };

    coord.sync_keycast_atomic_flags(&sanitized);
    let mut aux = coord.ledger().snapshot().auxiliary_overlays;
    if aux.keycast_active != sanitized.enabled {
        aux.keycast_active = sanitized.enabled;
        coord.ledger().set_auxiliary_state(aux, monotonic_ms());
    }

    let rpc_json = KeycastModule::settings_to_rpc_json(&sanitized);
    if changed || changed_key == "*" {
        send_to_overlay_with_optional_wake(
            coord,
            vec![HostEnvelope::cmd("keycast", "updateSettings", rpc_json.clone())],
            false,
        );
    }

    if changed
        && (changed_key == "/plugins/keycast/enabled" || changed_key.starts_with("/keycast"))
    {
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::GpuiHost,
            &HostEnvelope::event("settings", "keycast:configChanged", rpc_json),
            OutboundPriority::Normal,
        );
    }
}

/// 广播 `keycast.previewPosition` 至 P3（先落盘并同步完整配置，按需唤醒 P3）。
pub fn broadcast_keycast_preview_position(
    coord: &P1RuntimeCoordinator,
    settings: &KeycastSettings,
    sample: &str,
    duration_ms: u64,
    force: bool,
) {
    persist_and_broadcast_keycast_settings(coord, settings, false, None, None);
    if !settings.enabled && !force {
        return;
    }
    let payload = json!({
        "position": settings.position,
        "offsetX": settings.offset_x,
        "offsetY": settings.offset_y,
        "hasCustomPosition": settings.has_custom_position,
        "sample": sample,
        "durationMs": duration_ms,
        "force": force,
        "showKeyboard": settings.show_keyboard,
        "showMouse": settings.show_mouse,
    });
    send_to_overlay_with_optional_wake(
        coord,
        vec![
            HostEnvelope::cmd(
                "keycast",
                "updateSettings",
                KeycastModule::settings_to_rpc_json(settings),
            ),
            HostEnvelope::cmd("keycast", "previewPosition", payload),
        ],
        true,
    );
}

/// 广播 `keycast.trigger` 实时桌面演示至 P3（按双子开关驱动键盘/拟物鼠标演示）。
pub fn broadcast_keycast_trigger_demo(
    coord: &P1RuntimeCoordinator,
    settings: &KeycastSettings,
    combo: &str,
) {
    if !settings.show_keyboard && !settings.show_mouse {
        return;
    }
    let payload = json!({
        "combo": combo,
        "showKeyboard": settings.show_keyboard,
        "showMouse": settings.show_mouse,
        "force": true,
    });
    send_to_overlay_with_optional_wake(
        coord,
        vec![
            HostEnvelope::cmd(
                "keycast",
                "updateSettings",
                KeycastModule::settings_to_rpc_json(settings),
            ),
            HostEnvelope::cmd("keycast", "trigger", payload),
        ],
        true,
    );
}

/// 广播 `keycast.setDockingRegion` 至 P3，并同步键盘槽原子门控中的 docked 标记。
pub fn broadcast_keycast_docking_region(
    coord: &P1RuntimeCoordinator,
    region: Option<KeycastRect>,
) {
    coord.set_keycast_docked(region.is_some());
    let payload = match region {
        Some(r) => json!({
            "active": true,
            "x": r.left,
            "y": r.top,
            "width": r.width(),
            "height": r.height(),
        }),
        None => json!({ "active": false }),
    };
    send_to_overlay_with_optional_wake(
        coord,
        vec![HostEnvelope::cmd("keycast", "setDockingRegion", payload)],
        region.is_some(),
    );
}

/// `Toggle Keycast` 全局热键原子切换：P1 唯一真源翻转 -> 落盘 -> 同步 P3 状态胶囊 -> 刷新 P2 设置页。
pub fn toggle_keycast_from_hotkey(coord: &Arc<P1RuntimeCoordinator>) {
    let next_settings = if let Ok(mut guard) = coord.keycast_state().lock() {
        let mut s = guard.settings().clone();
        s.enabled = !s.enabled;
        guard.update_settings(s);
        guard.settings().clone()
    } else {
        let mut s = hydrate_keycast_settings_from_config(coord.config_store());
        s.enabled = !s.enabled;
        s
    };

    persist_and_broadcast_keycast_settings(coord, &next_settings, false, None, None);

    let toggle_env = HostEnvelope::cmd(
        "recording",
        "keycastToggle",
        json!({ "enabled": next_settings.enabled }),
    );
    let update_env = HostEnvelope::cmd(
        "keycast",
        "updateSettings",
        KeycastModule::settings_to_rpc_json(&next_settings),
    );
    send_to_overlay_with_optional_wake(coord, vec![update_env, toggle_env], true);
}

/// 处理 P3 `Alt+左键` 自由拖拽浮层松手回传的 `keycast.positionDragged` 事件。
pub fn handle_keycast_position_dragged_from_overlay(
    coord: &Arc<P1RuntimeCoordinator>,
    payload: &Value,
) {
    let Some(custom_x) = payload.get("customX").and_then(Value::as_i64) else {
        return;
    };
    let Some(custom_y) = payload.get("customY").and_then(Value::as_i64) else {
        return;
    };
    let position = payload
        .get("position")
        .and_then(Value::as_str)
        .map(normalize_position);

    let updated = if let Ok(mut guard) = coord.keycast_state().lock() {
        let mut s = guard.settings().clone();
        s.has_custom_position = true;
        s.custom_x = custom_x as i32;
        s.custom_y = custom_y as i32;
        if let Some(pos) = position {
            s.position = pos;
        }
        guard.update_settings(s);
        guard.settings().clone()
    } else {
        return;
    };

    let cfg = coord.config_store();
    let _ = cfg.set_value("/keycast/hasCustomPosition", json!(true));
    let _ = cfg.set_value("/keycast/customX", json!(updated.custom_x));
    let _ = cfg.set_value("/keycast/customY", json!(updated.custom_y));
    let _ = cfg.set_value("/keycast/position", json!(updated.position));
    coord.flush_persisted_config_now();

    let _ = coord.registry().send_resident_envelope(
        ResidentRole::GpuiHost,
        &HostEnvelope::event(
            "settings",
            "keycast:configChanged",
            json!({
                "position": updated.position,
                "hasCustomPosition": true,
                "customX": updated.custom_x,
                "customY": updated.custom_y,
            }),
        ),
        OutboundPriority::Normal,
    );
}

/// 纯鼠标回显模式无锁原子 CAS 一次性冷唤醒 P3（仅离散点击/滚轮调用，严禁加锁/阻塞/IPC）。
#[inline]
pub fn maybe_wake_overlay_for_keycast_mouse(coord: &Arc<P1RuntimeCoordinator>, now_ms: u64) {
    if !coord.is_keycast_mouse_wake_enabled()
        || coord.is_overlay_host_running_atomic()
        || coord.is_shutting_down_atomic()
    {
        return;
    }
    if coord.arbitrator().is_silenced(
        input_context_bits::SENSITIVE_PASSWORD_FIELD
            | input_context_bits::CAPTURE_OVERLAY
            | input_context_bits::SCROLL_OVERLAY
            | input_context_bits::SESSION_LOCKED
            | input_context_bits::POWER_SUSPENDED,
    ) {
        return;
    }

    let last = coord.keycast_mouse_wake_last_ms().load(Ordering::Relaxed);
    if last != 0 && now_ms.saturating_sub(last) < MOUSE_COLD_WAKE_COOLDOWN_MS {
        return;
    }
    if coord
        .keycast_mouse_wake_inflight()
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
        .is_err()
    {
        return;
    }
    coord
        .keycast_mouse_wake_last_ms()
        .store(now_ms, Ordering::Relaxed);

    let coord_bg = Arc::clone(coord);
    let spawned = thread::Builder::new()
        .name("t3k-kc-mouse-wake".to_string())
        .spawn(move || {
            let ts = monotonic_ms();
            let _ = coord_bg.registry().ensure_resident(
                ResidentRole::OverlayHost,
                Some(Arc::clone(coord_bg.bridge())),
                None,
                true,
                ts,
            );
            coord_bg
                .keycast_mouse_wake_inflight()
                .store(false, Ordering::Release);
        });
    if spawned.is_err() {
        coord
            .keycast_mouse_wake_inflight()
            .store(false, Ordering::Release);
    }
}

fn send_to_overlay_with_optional_wake(
    coord: &P1RuntimeCoordinator,
    envelopes: Vec<HostEnvelope>,
    wake_if_stopped: bool,
) {
    if envelopes.is_empty() {
        return;
    }
    let reg = coord.registry();
    if reg.resident_pid(ResidentRole::OverlayHost).is_some() {
        for env in &envelopes {
            let _ = reg.send_resident_envelope(
                ResidentRole::OverlayHost,
                env,
                OutboundPriority::ControlHigh,
            );
        }
        return;
    }
    if !wake_if_stopped || coord.is_probe_mode() {
        return;
    }
    let reg_bg = Arc::clone(reg);
    let br_bg = Arc::clone(coord.bridge());
    let ts = monotonic_ms();
    let _ = thread::Builder::new()
        .name("t3k-kc-sync-wake".to_string())
        .spawn(move || {
            if reg_bg
                .ensure_resident(ResidentRole::OverlayHost, Some(br_bg), None, true, ts)
                .is_ok()
            {
                for env in &envelopes {
                    let _ = reg_bg.send_resident_envelope(
                        ResidentRole::OverlayHost,
                        env,
                        OutboundPriority::ControlHigh,
                    );
                }
            }
        });
}

/// 探测前景窗口是否属于应被 `autoBypassFullscreen` 静默的全屏独占应用（PPT/WPS 演示保留回显）。
pub fn is_keycast_fullscreen_exclusive(hwnd_raw: usize, window_class: &str, exe_name: &str) -> bool {
    if hwnd_raw == 0 {
        return false;
    }
    if is_allowed_overlay_window_class(window_class)
        || is_presentation_slideshow_window(window_class, exe_name)
    {
        return false;
    }
    #[cfg(windows)]
    {
        use windows::Win32::Foundation::HWND;
        let h = HWND(hwnd_raw as *mut c_void);
        let full = crate::gesture_runtime::win32_probe::get_process_full_path_from_window(h);
        let path_or_exe = if full.is_empty() { exe_name } else { full.as_str() };
        crate::gesture_runtime::win32_probe::is_window_fullscreen_game_or_exclusive(
            h,
            window_class,
            path_or_exe,
        )
    }
    #[cfg(not(windows))]
    {
        let _ = (hwnd_raw, window_class, exe_name);
        false
    }
}

/// PPT / WPS 幻灯片全屏放映窗口豁免判定（不视为全屏游戏）。
pub fn is_presentation_slideshow_window(window_class: &str, exe_name: &str) -> bool {
    let cls = window_class.trim();
    if cls.eq_ignore_ascii_case("screenClass") || cls.eq_ignore_ascii_case("WPPFrameClass") {
        return true;
    }
    let exe_lower = exe_name.trim().to_ascii_lowercase();
    (exe_lower == "powerpnt.exe" || exe_lower == "wpp.exe")
        && (cls.to_ascii_lowercase().contains("slide")
            || cls.to_ascii_lowercase().contains("screen"))
}

// ── 完整 VK 键名映射、AltGr 解码、双修饰键前缀与长按连发过滤 ─────────────────────

/// 判断 VK 是否为修饰键。
#[inline]
pub const fn is_modifier_vk(vk: u32) -> bool {
    matches!(
        vk,
        VK_CONTROL
            | VK_LCONTROL
            | VK_RCONTROL
            | VK_MENU
            | VK_LMENU
            | VK_RMENU
            | VK_SHIFT
            | VK_LSHIFT
            | VK_RSHIFT
            | VK_LWIN
            | VK_RWIN
    )
}

#[inline]
const fn modifier_side_bit_for_vk(vk: u32) -> u8 {
    match vk {
        VK_LCONTROL => SIDE_LCTRL,
        VK_RCONTROL => SIDE_RCTRL,
        VK_CONTROL => SIDE_LCTRL | SIDE_RCTRL,
        VK_LMENU => SIDE_LALT,
        VK_RMENU => SIDE_RALT,
        VK_MENU => SIDE_LALT | SIDE_RALT,
        VK_LSHIFT => SIDE_LSHIFT,
        VK_RSHIFT => SIDE_RSHIFT,
        VK_SHIFT => SIDE_LSHIFT | SIDE_RSHIFT,
        VK_LWIN => SIDE_LWIN,
        VK_RWIN => SIDE_RWIN,
        _ => 0,
    }
}

#[inline]
const fn modifier_app_bit_for_vk(vk: u32) -> u8 {
    match vk {
        VK_CONTROL | VK_LCONTROL | VK_RCONTROL => APP_MOD_MASK_CTRL,
        VK_MENU | VK_LMENU | VK_RMENU => APP_MOD_MASK_ALT,
        VK_SHIFT | VK_LSHIFT | VK_RSHIFT => APP_MOD_MASK_SHIFT,
        VK_LWIN | VK_RWIN => APP_MOD_MASK_WIN,
        _ => 0,
    }
}

#[inline]
const fn modifier_canonical_name(vk: u32) -> &'static str {
    match vk {
        VK_CONTROL | VK_LCONTROL | VK_RCONTROL => "Ctrl",
        VK_MENU | VK_LMENU | VK_RMENU => "Alt",
        VK_SHIFT | VK_LSHIFT | VK_RSHIFT => "Shift",
        VK_LWIN | VK_RWIN => "Win",
        _ => "",
    }
}

/// 动作控制功能键（`Shift + 该键` 视为合法动作组合快捷键，如 `Shift + Tab` / `Shift + Delete`）。
#[inline]
pub const fn is_action_functional_vk(vk: u32) -> bool {
    (vk >= VK_F1 && vk <= VK_F24)
        || matches!(
            vk,
            VK_TAB
                | VK_RETURN
                | VK_BACK
                | VK_DELETE
                | VK_INSERT
                | VK_HOME
                | VK_END
                | VK_PRIOR
                | VK_NEXT
                | VK_LEFT
                | VK_UP
                | VK_RIGHT
                | VK_DOWN
                | VK_ESCAPE
        )
}

/// 是否属于功能键（对齐 `main:KeyTranslator::isFunctionalKey`）。
#[inline]
pub const fn is_functional_vk(vk: u32) -> bool {
    (vk >= VK_F1 && vk <= VK_F24)
        || (vk >= VK_BROWSER_BACK && vk <= VK_BROWSER_HOME)
        || (vk >= VK_VOLUME_MUTE && vk <= VK_LAUNCH_APP2)
        || matches!(
            vk,
            VK_ESCAPE
                | VK_TAB
                | VK_RETURN
                | VK_BACK
                | VK_DELETE
                | VK_INSERT
                | VK_HOME
                | VK_END
                | VK_PRIOR
                | VK_NEXT
                | VK_CAPITAL
                | VK_SNAPSHOT
                | VK_PAUSE
                | VK_SCROLL
                | VK_LEFT
                | VK_UP
                | VK_RIGHT
                | VK_DOWN
                | VK_SPACE
                | VK_NUMLOCK
                | VK_APPS
                | VK_SLEEP
        )
}

/// 1:1 对齐 `main:KeyTranslator::getStandardKeyName` 的完整 VK 名称映射。
pub fn vk_to_standard_keycast_name(vk: u32) -> String {
    match vk {
        VK_CONTROL | VK_LCONTROL | VK_RCONTROL => "Ctrl".to_string(),
        VK_MENU | VK_LMENU | VK_RMENU => "Alt".to_string(),
        VK_SHIFT | VK_LSHIFT | VK_RSHIFT => "Shift".to_string(),
        VK_LWIN | VK_RWIN => "Win".to_string(),
        VK_SPACE => "Space".to_string(),
        VK_RETURN => "Enter".to_string(),
        VK_ESCAPE => "Esc".to_string(),
        VK_TAB => "Tab".to_string(),
        VK_BACK => "Backspace".to_string(),
        VK_DELETE => "Delete".to_string(),
        VK_INSERT => "Insert".to_string(),
        VK_HOME => "Home".to_string(),
        VK_END => "End".to_string(),
        VK_PRIOR => "PageUp".to_string(),
        VK_NEXT => "PageDown".to_string(),
        VK_LEFT => "Left".to_string(),
        VK_RIGHT => "Right".to_string(),
        VK_UP => "Up".to_string(),
        VK_DOWN => "Down".to_string(),
        VK_CAPITAL => "CapsLock".to_string(),
        VK_SNAPSHOT => "PrintScreen".to_string(),
        VK_SCROLL => "ScrollLock".to_string(),
        VK_PAUSE => "Pause".to_string(),
        VK_NUMLOCK => "NumLock".to_string(),
        VK_APPS => "Menu".to_string(),
        VK_SLEEP => "Sleep".to_string(),

        // 媒体控制 / 音量 / 浏览器导航 / 快捷启动键
        VK_VOLUME_MUTE => "VolumeMute".to_string(),
        VK_VOLUME_DOWN => "VolumeDown".to_string(),
        VK_VOLUME_UP => "VolumeUp".to_string(),
        VK_MEDIA_NEXT_TRACK => "MediaNext".to_string(),
        VK_MEDIA_PREV_TRACK => "MediaPrev".to_string(),
        VK_MEDIA_STOP => "MediaStop".to_string(),
        VK_MEDIA_PLAY_PAUSE => "PlayPause".to_string(),
        VK_BROWSER_BACK => "BrowserBack".to_string(),
        VK_BROWSER_FORWARD => "BrowserForward".to_string(),
        VK_BROWSER_REFRESH => "BrowserRefresh".to_string(),
        VK_BROWSER_STOP => "BrowserStop".to_string(),
        VK_BROWSER_SEARCH => "BrowserSearch".to_string(),
        VK_BROWSER_FAVORITES => "BrowserFavorites".to_string(),
        VK_BROWSER_HOME => "BrowserHome".to_string(),
        VK_LAUNCH_MAIL => "LaunchMail".to_string(),
        VK_LAUNCH_MEDIA_SELECT => "LaunchMedia".to_string(),
        VK_LAUNCH_APP1 => "LaunchApp1".to_string(),
        VK_LAUNCH_APP2 => "LaunchApp2".to_string(),

        // 小键盘运算键与数字键
        VK_MULTIPLY => "*".to_string(),
        VK_ADD => "+".to_string(),
        VK_SUBTRACT => "-".to_string(),
        VK_DIVIDE => "/".to_string(),
        VK_DECIMAL => ".".to_string(),
        VK_NUMPAD0..=VK_NUMPAD9 => format!("Num{}", vk - VK_NUMPAD0),

        // 功能键 F1..=F24
        VK_F1..=VK_F24 => format!("F{}", vk - VK_F1 + 1),

        // 主键盘字母与数字
        v if (b'0' as u32..=b'9' as u32).contains(&v)
            || (b'A' as u32..=b'Z' as u32).contains(&v) =>
        {
            ((v as u8) as char).to_string()
        }

        // 标准 OEM 标点键
        VK_OEM_1 => ";".to_string(),
        VK_OEM_PLUS => "=".to_string(),
        VK_OEM_COMMA => ",".to_string(),
        VK_OEM_MINUS => "-".to_string(),
        VK_OEM_PERIOD => ".".to_string(),
        VK_OEM_2 => "/".to_string(),
        VK_OEM_3 => "`".to_string(),
        VK_OEM_4 => "[".to_string(),
        VK_OEM_5 => "\\".to_string(),
        VK_OEM_6 => "]".to_string(),
        VK_OEM_7 => "'".to_string(),
        VK_OEM_8 => "OEM8".to_string(),
        other => format!("VK_{other:02X}"),
    }
}

/// 将虚拟键码与修饰掩码格式化为 Keycast 规范组合串（支持多修饰键前缀保留，如 `Ctrl + Shift`）。
pub fn format_keycast_combo_complete(vk: u32, mod_mask: u8) -> String {
    let mut parts: Vec<String> = Vec::with_capacity(5);
    let self_mod_bit = modifier_app_bit_for_vk(vk);
    let prefix_mask = mod_mask & !self_mod_bit;

    if (prefix_mask & APP_MOD_MASK_CTRL) != 0 {
        parts.push("Ctrl".to_string());
    }
    if (prefix_mask & APP_MOD_MASK_WIN) != 0 {
        parts.push("Win".to_string());
    }
    if (prefix_mask & APP_MOD_MASK_ALT) != 0 {
        parts.push("Alt".to_string());
    }
    if (prefix_mask & APP_MOD_MASK_SHIFT) != 0 {
        parts.push("Shift".to_string());
    }
    parts.push(vk_to_standard_keycast_name(vk));
    parts.join(" + ")
}

/// 判断给定 VK 在国际键盘 AltGr 组合下是否属于可打印字符键。
#[inline]
const fn is_printable_vk_for_altgr(vk: u32) -> bool {
    (vk >= b'A' as u32 && vk <= b'Z' as u32)
        || (vk >= b'0' as u32 && vk <= b'9' as u32)
        || (vk >= VK_OEM_1 && vk <= VK_OEM_3)
        || (vk >= VK_OEM_4 && vk <= VK_OEM_8)
}

/// 使用 `ToUnicodeEx` (带 `wFlags = 0x04` 绝不污染系统死键状态) 解码国际键盘 AltGr 或 Shift 折叠字符。
pub fn decode_unicode_key_win32(
    vk: u32,
    scan_code: u32,
    altgr: bool,
    shift_down: bool,
) -> Option<String> {
    if vk == 0 {
        return None;
    }
    #[cfg(windows)]
    {
        use windows::Win32::UI::Input::KeyboardAndMouse::{
            GetKeyState, GetKeyboardLayout, ToUnicodeEx,
        };
        use windows::Win32::UI::WindowsAndMessaging::{
            GetForegroundWindow, GetWindowThreadProcessId,
        };

        let mut state = [0u8; 256];
        if altgr {
            state[VK_CONTROL as usize] = 0x80;
            state[VK_LCONTROL as usize] = 0x80;
            state[VK_MENU as usize] = 0x80;
            state[VK_RMENU as usize] = 0x80;
        }
        if shift_down {
            state[VK_SHIFT as usize] = 0x80;
            state[VK_LSHIFT as usize] = 0x80;
        }
        if !altgr && (unsafe { GetKeyState(VK_CAPITAL as i32) } & 0x0001) != 0 {
            state[VK_CAPITAL as usize] = 0x01;
        }

        let fg = unsafe { GetForegroundWindow() };
        let fg_tid = if fg.0.is_null() {
            0
        } else {
            unsafe { GetWindowThreadProcessId(fg, None) }
        };
        let hkl = unsafe { GetKeyboardLayout(fg_tid) };
        let mut wbuf = [0u16; 8];
        // Flag 0x04 (Win10 1607+)：查询时不改变内核键盘死键状态
        let rc = unsafe { ToUnicodeEx(vk, scan_code, &state, &mut wbuf, 0x04, Some(hkl)) };
        if rc > 0 {
            let count = (rc as usize).min(wbuf.len());
            if count == 1 && (wbuf[0] < 0x20 || wbuf[0] == 0x7F) {
                return None;
            }
            let decoded = String::from_utf16_lossy(&wbuf[..count]);
            if !decoded.trim().is_empty() {
                return Some(decoded);
            }
        }
    }

    if !altgr {
        return us_fallback_symbol(vk, shift_down).map(ToString::to_string);
    }
    None
}

fn us_fallback_symbol(vk: u32, shift: bool) -> Option<&'static str> {
    if shift {
        match vk {
            0x31 => Some("!"),
            0x32 => Some("@"),
            0x33 => Some("#"),
            0x34 => Some("$"),
            0x35 => Some("%"),
            0x36 => Some("^"),
            0x37 => Some("&"),
            0x38 => Some("*"),
            0x39 => Some("("),
            0x30 => Some(")"),
            VK_OEM_MINUS => Some("_"),
            VK_OEM_PLUS => Some("+"),
            VK_OEM_4 => Some("{"),
            VK_OEM_6 => Some("}"),
            VK_OEM_5 => Some("|"),
            VK_OEM_1 => Some(":"),
            VK_OEM_7 => Some("\""),
            VK_OEM_COMMA => Some("<"),
            VK_OEM_PERIOD => Some(">"),
            VK_OEM_2 => Some("?"),
            VK_OEM_3 => Some("~"),
            _ => None,
        }
    } else {
        match vk {
            VK_OEM_MINUS => Some("-"),
            VK_OEM_PLUS => Some("="),
            VK_OEM_4 => Some("["),
            VK_OEM_6 => Some("]"),
            VK_OEM_5 => Some("\\"),
            VK_OEM_1 => Some(";"),
            VK_OEM_7 => Some("'"),
            VK_OEM_COMMA => Some(","),
            VK_OEM_PERIOD => Some("."),
            VK_OEM_2 => Some("/"),
            VK_OEM_3 => Some("`"),
            _ => None,
        }
    }
}

/// Windows 国际键盘 AltGr 合成左 Ctrl 的经典扩展扫描码 (`0x21D` 或高位字节 `0x02xx`，1:1 对齐 `main:KeyboardHook.cpp`)。
#[inline]
const fn is_synthetic_altgr_lctrl_scan_code(scan_code: u32) -> bool {
    scan_code == ALTGR_SYNTHETIC_LCTRL_SCAN_CODE || (scan_code & 0xFF00) == 0x0200
}

/// 将修饰键掩码规范格式化为纯多修饰组合串（如 `Ctrl + Shift`），严格保持 `Ctrl + Win + Alt + Shift` 顺序。
fn format_modifier_chord_mask(mask: u8) -> String {
    let mut parts: Vec<&'static str> = Vec::with_capacity(4);
    if (mask & APP_MOD_MASK_CTRL) != 0 {
        parts.push("Ctrl");
    }
    if (mask & APP_MOD_MASK_WIN) != 0 {
        parts.push("Win");
    }
    if (mask & APP_MOD_MASK_ALT) != 0 {
        parts.push("Alt");
    }
    if (mask & APP_MOD_MASK_SHIFT) != 0 {
        parts.push("Shift");
    }
    parts.join(" + ")
}

/// 键盘槽 9 零堆分配定长原始采样包（由 `WH_KEYBOARD_LL` 无锁写入 `SpscRingBuffer`）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct RawKeycastSample {
    pub vk_code: u32,
    pub scan_code: u32,
    pub is_key_up: bool,
    pub is_injected: bool,
    pub live_logical_mod_mask: u8,
    pub now_tick_ms: u64,
    pub context_bits: u64,
}

const KEYCAST_SPSC_RING_CAPACITY: usize = 256;
const KEYCAST_KEYBOARD_COLD_WAKE_COOLDOWN_MS: u64 = MOUSE_COLD_WAKE_COOLDOWN_MS;

/// 键盘槽 9 异步 Keycast 消费管线：
/// - `WH_KEYBOARD_LL` 热路径仅读原子开关、构造定长 `RawKeycastSample` 推入 Wait-Free `SpscRingBuffer`
///   并调用无锁 `thread::unpark()` 唤醒单后台线程 `t3k-kc-worker`（0 `Mutex::lock`、0 `json!`、0 `thread::spawn`）；
/// - 后台 `t3k-kc-worker` 独享 `KeycastKeyboardTracker`，负责按键解析、前景上下文读取、状态机判定、
///   IPC 发送及带 CAS 冷却节流的冷唤醒；
/// - `stop(is_os_shutdown)` 与 `Drop` 负责安全置停止位、唤醒并 `join()` 回收线程句柄。
pub struct KeycastKeyboardWorker {
    enabled: Arc<AtomicBool>,
    ring: Arc<SpscRingBuffer<RawKeycastSample, KEYCAST_SPSC_RING_CAPACITY>>,
    stop_flag: Arc<AtomicBool>,
    worker_thread: OnceLock<thread::Thread>,
    join_handle: Mutex<Option<JoinHandle<()>>>,
    wake_inflight: Arc<AtomicBool>,
    wake_last_ms: Arc<AtomicU64>,
}

impl KeycastKeyboardWorker {
    pub fn new(initial_enabled: bool) -> Arc<Self> {
        Arc::new(Self {
            enabled: Arc::new(AtomicBool::new(initial_enabled)),
            ring: Arc::from(SpscRingBuffer::<RawKeycastSample, KEYCAST_SPSC_RING_CAPACITY>::new_boxed()),
            stop_flag: Arc::new(AtomicBool::new(false)),
            worker_thread: OnceLock::new(),
            join_handle: Mutex::new(None),
            wake_inflight: Arc::new(AtomicBool::new(false)),
            wake_last_ms: Arc::new(AtomicU64::new(0)),
        })
    }

    #[inline]
    pub fn set_enabled(&self, enabled: bool) {
        self.enabled.store(enabled, Ordering::Release);
    }

    #[inline]
    pub fn is_enabled(&self) -> bool {
        self.enabled.load(Ordering::Relaxed)
    }

    /// `WH_KEYBOARD_LL` 槽 9 纳秒级无锁入口：0 锁、0 堆分配、0 派生线程。
    #[inline]
    pub fn push_hook_sample(&self, ev: &KeyboardHookEvent, context_bits: u64) {
        if !self.enabled.load(Ordering::Relaxed)
            || self.stop_flag.load(Ordering::Relaxed)
            || (context_bits & input_context_bits::SENSITIVE_PASSWORD_FIELD) != 0
        {
            return;
        }
        let sample = RawKeycastSample {
            vk_code: ev.vk_code,
            scan_code: ev.scan_code,
            is_key_up: ev.is_key_up,
            is_injected: ev.is_injected,
            live_logical_mod_mask: ev.live_logical_mod_mask,
            now_tick_ms: ev.now_tick_ms,
            context_bits,
        };
        if self.ring.try_push(sample)
            && let Some(t) = self.worker_thread.get()
        {
            t.unpark();
        }
    }

    /// 启动单一后台工作线程 `t3k-kc-worker`（幂等）。
    pub fn start(
        &self,
        kc_state: Arc<Mutex<KeycastStateMachine>>,
        fg_ctx: Arc<Mutex<(usize, String, String)>>,
        fg_fs: Arc<AtomicBool>,
        registry: Arc<ManagedChildRegistry>,
        bridge: Arc<MessageBridge>,
    ) {
        if self.stop_flag.load(Ordering::Acquire) || self.worker_thread.get().is_some() {
            return;
        }
        let mut handle_guard = self.join_handle.lock().unwrap_or_else(|p| p.into_inner());
        if handle_guard.is_some() || self.stop_flag.load(Ordering::Acquire) {
            return;
        }
        let ring = Arc::clone(&self.ring);
        let stop_flag = Arc::clone(&self.stop_flag);
        let wake_inflight = Arc::clone(&self.wake_inflight);
        let wake_last_ms = Arc::clone(&self.wake_last_ms);
        if let Ok(handle) = thread::Builder::new()
            .name("t3k-kc-worker".to_string())
            .spawn(move || {
                let mut tracker = KeycastKeyboardTracker::new();
                while !stop_flag.load(Ordering::Acquire) {
                    let mut drained = false;
                    while let Some(sample) = ring.pop() {
                        drained = true;
                        process_raw_keycast_sample(
                            &sample,
                            &mut tracker,
                            &kc_state,
                            &fg_ctx,
                            &fg_fs,
                            &registry,
                            &bridge,
                            &wake_inflight,
                            &wake_last_ms,
                            &stop_flag,
                        );
                        if stop_flag.load(Ordering::Acquire) {
                            break;
                        }
                    }
                    if stop_flag.load(Ordering::Acquire) {
                        break;
                    }
                    if !drained || ring.is_empty() {
                        thread::park();
                    }
                }
            })
        {
            let _ = self.worker_thread.set(handle.thread().clone());
            *handle_guard = Some(handle);
        }
    }

    /// 停止并回收后台 `t3k-kc-worker` 线程（OS 关机快车道可跳过阻塞 `join`）。
    pub fn stop(&self, is_os_shutdown: bool) {
        self.stop_flag.store(true, Ordering::Release);
        if let Some(t) = self.worker_thread.get() {
            t.unpark();
        }
        if !is_os_shutdown
            && let Ok(mut guard) = self.join_handle.lock()
            && let Some(h) = guard.take()
        {
            drop(guard);
            h.thread().unpark();
            let _ = h.join();
        }
    }
}

impl Drop for KeycastKeyboardWorker {
    fn drop(&mut self) {
        self.stop(false);
    }
}

#[allow(clippy::too_many_arguments)]
fn process_raw_keycast_sample(
    sample: &RawKeycastSample,
    tracker: &mut KeycastKeyboardTracker,
    kc_state: &Arc<Mutex<KeycastStateMachine>>,
    fg_ctx: &Arc<Mutex<(usize, String, String)>>,
    fg_fs: &Arc<AtomicBool>,
    registry: &Arc<ManagedChildRegistry>,
    bridge: &Arc<MessageBridge>,
    wake_inflight: &Arc<AtomicBool>,
    wake_last_ms: &Arc<AtomicU64>,
    stop_flag: &Arc<AtomicBool>,
) {
    let is_sensitive = (sample.context_bits & input_context_bits::SENSITIVE_PASSWORD_FIELD) != 0;
    let (kc_enabled, kc_show_kb, kc_filter, kc_inc_fn) = kc_state
        .lock()
        .map(|g| {
            let s = g.settings();
            (
                s.enabled || g.is_docked(),
                s.show_keyboard,
                s.filter_mode.clone(),
                s.include_function_keys,
            )
        })
        .unwrap_or((false, true, "smart_shortcuts".to_string(), false));

    let resolved_kc_ev = tracker.process_key(
        sample.vk_code,
        sample.scan_code,
        sample.is_key_up,
        sample.is_injected,
        sample.live_logical_mod_mask,
        sample.now_tick_ms,
        &kc_filter,
        kc_inc_fn,
    );

    if is_sensitive || !kc_enabled || !kc_show_kb {
        return;
    }
    let Some(kc_ev) = resolved_kc_ev else {
        return;
    };

    let (fg_exe, fg_cls) = fg_ctx
        .lock()
        .map(|g| (g.1.clone(), g.2.clone()))
        .unwrap_or_default();
    let fg_is_fs = fg_fs.load(Ordering::Relaxed);
    let kc_fg = KeycastForegroundContext {
        process_name: fg_exe.clone(),
        window_class: fg_cls.clone(),
        is_fullscreen_exclusive: fg_is_fs,
        capture_overlay_visible: (sample.context_bits & input_context_bits::CAPTURE_OVERLAY) != 0,
        ..Default::default()
    };
    let kc_dispatch = if let Ok(mut kc) = kc_state.lock() {
        let out = kc.push_key(&kc_ev, sample.now_tick_ms, &kc_fg);
        match out {
            PushKeyOutcome::Repeated { .. }
            | PushKeyOutcome::AppendedToRow { .. }
            | PushKeyOutcome::StartedNewRow { .. } => {
                Some(matches!(out, PushKeyOutcome::Repeated { .. }))
            }
            _ => None,
        }
    } else {
        None
    };

    let Some(is_repeat) = kc_dispatch else {
        return;
    };
    let payload = json!({
        "combo": kc_ev.raw_key,
        "tokens": kc_ev.tokens,
        "vk": sample.vk_code,
        "isRepeat": is_repeat,
        "preFiltered": true,
        "timestampMs": sample.now_tick_ms,
        "processName": fg_exe,
        "windowClass": fg_cls,
        "isFullscreenExclusive": fg_is_fs,
    });
    let env = HostEnvelope::cmd("keycast", "pushKey", payload);
    if registry.send_resident_envelope(ResidentRole::OverlayHost, &env, OutboundPriority::Normal) {
        return;
    }

    if stop_flag.load(Ordering::Acquire) || registry.is_shutting_down() {
        return;
    }
    let last = wake_last_ms.load(Ordering::Relaxed);
    if last != 0 && sample.now_tick_ms.saturating_sub(last) < KEYCAST_KEYBOARD_COLD_WAKE_COOLDOWN_MS
    {
        return;
    }
    if wake_inflight
        .compare_exchange(false, true, Ordering::AcqRel, Ordering::Relaxed)
        .is_err()
    {
        return;
    }
    wake_last_ms.store(sample.now_tick_ms, Ordering::Relaxed);

    let reg_bg = Arc::clone(registry);
    let br_bg = Arc::clone(bridge);
    let inflight_bg = Arc::clone(wake_inflight);
    let ts = sample.now_tick_ms;
    let spawned = thread::Builder::new()
        .name("t3k-kc-wake".to_string())
        .spawn(move || {
            if reg_bg
                .ensure_resident(ResidentRole::OverlayHost, Some(br_bg), None, true, ts)
                .is_ok()
            {
                let _ = reg_bg.send_resident_envelope(
                    ResidentRole::OverlayHost,
                    &env,
                    OutboundPriority::Normal,
                );
            }
            inflight_bg.store(false, Ordering::Release);
        });
    if spawned.is_err() {
        wake_inflight.store(false, Ordering::Release);
    }
}

/// 键盘槽 9 按键追踪器：处理长按修饰键 OS 连发去重、多修饰键前缀保留（延迟至松手裁决杜绝污染 `Ctrl+Shift+K`）、
/// 单按修饰键松开与 AltGr 精确扫描码解码。
#[derive(Debug, Default)]
pub struct KeycastKeyboardTracker {
    down_mod_sides: u8,
    mod_last_down_ms: [u64; 8],
    synthetic_altgr_lctrl: bool,
    pending_single_mod_vk: Option<u32>,
    peak_mod_chord_mask: u8,
    combo_triggered: bool,
    chord_emitted: bool,
}

impl KeycastKeyboardTracker {
    pub fn new() -> Self {
        Self::default()
    }

    fn heal_stale_modifiers(&mut self, live_mod_mask: u8, now_ms: u64) {
        let group_masks = [
            (SIDE_LCTRL | SIDE_RCTRL, APP_MOD_MASK_CTRL),
            (SIDE_LALT | SIDE_RALT, APP_MOD_MASK_ALT),
            (SIDE_LSHIFT | SIDE_RSHIFT, APP_MOD_MASK_SHIFT),
            (SIDE_LWIN | SIDE_RWIN, APP_MOD_MASK_WIN),
        ];
        for (side_pair, app_bit) in group_masks {
            if (live_mod_mask & app_bit) == 0 {
                let mut clear_mask = 0u8;
                for bit_idx in 0..8u8 {
                    let bit = 1u8 << bit_idx;
                    if (side_pair & bit) != 0
                        && (self.down_mod_sides & bit) != 0
                        && now_ms.saturating_sub(self.mod_last_down_ms[bit_idx as usize])
                            >= MODIFIER_DOWN_STALE_MS
                    {
                        clear_mask |= bit;
                    }
                }
                self.down_mod_sides &= !clear_mask;
            }
        }
        if (live_mod_mask & APP_MOD_MASK_CTRL) == 0 {
            self.synthetic_altgr_lctrl = false;
        }
    }

    fn record_mod_down(&mut self, side_bit: u8, now_ms: u64) {
        self.down_mod_sides |= side_bit;
        for bit_idx in 0..8u8 {
            if (side_bit & (1u8 << bit_idx)) != 0 {
                self.mod_last_down_ms[bit_idx as usize] = now_ms;
            }
        }
    }

    fn effective_mod_mask(&self, live_mod_mask: u8) -> u8 {
        let mut mask = live_mod_mask;
        if (self.down_mod_sides & (SIDE_LCTRL | SIDE_RCTRL)) != 0 {
            mask |= APP_MOD_MASK_CTRL;
        }
        if (self.down_mod_sides & (SIDE_LALT | SIDE_RALT)) != 0 {
            mask |= APP_MOD_MASK_ALT;
        }
        if (self.down_mod_sides & (SIDE_LSHIFT | SIDE_RSHIFT)) != 0 {
            mask |= APP_MOD_MASK_SHIFT;
        }
        if (self.down_mod_sides & (SIDE_LWIN | SIDE_RWIN)) != 0 {
            mask |= APP_MOD_MASK_WIN;
        }
        mask
    }

    fn is_pure_altgr(&self, eff_mask: u8) -> bool {
        let has_ctrl = (eff_mask & APP_MOD_MASK_CTRL) != 0;
        let has_alt = (eff_mask & APP_MOD_MASK_ALT) != 0;
        let has_win = (eff_mask & APP_MOD_MASK_WIN) != 0;
        let real_ctrl_down = (self.down_mod_sides & (SIDE_LCTRL | SIDE_RCTRL)) != 0
            && !self.synthetic_altgr_lctrl;
        has_ctrl
            && has_alt
            && !has_win
            && !real_ctrl_down
            && (self.synthetic_altgr_lctrl || (self.down_mod_sides & SIDE_RALT) != 0)
    }

    /// 处理一条底层键盘事件（带可注入 AltGr 解码器，便于离线确定性单测）。
    #[allow(clippy::too_many_arguments)]
    pub fn process_key_with_decoder<F>(
        &mut self,
        vk: u32,
        scan_code: u32,
        is_key_up: bool,
        is_injected: bool,
        live_mod_mask: u8,
        now_ms: u64,
        filter_mode: &str,
        include_function_keys: bool,
        decode_unicode: F,
    ) -> Option<KeycastKeyEvent>
    where
        F: Fn(u32, u32, bool, bool) -> Option<String>,
    {
        if vk == 0 {
            return None;
        }
        self.heal_stale_modifiers(live_mod_mask, now_ms);

        if is_modifier_vk(vk) {
            let _ = is_injected;
            let side_bit = modifier_side_bit_for_vk(vk);
            if is_key_up {
                let was_synthetic_altgr = self.synthetic_altgr_lctrl
                    && (self.down_mod_sides & (SIDE_LCTRL | SIDE_RCTRL)) == 0;
                self.down_mod_sides &= !side_bit;
                if matches!(vk, VK_LCONTROL | VK_CONTROL | VK_RMENU) {
                    self.synthetic_altgr_lctrl = false;
                }

                let mut emitted: Option<KeycastKeyEvent> = None;
                if !self.combo_triggered && !self.chord_emitted && !was_synthetic_altgr {
                    if self.peak_mod_chord_mask.count_ones() >= 2 {
                        let combo = format_modifier_chord_mask(self.peak_mod_chord_mask);
                        if !combo.is_empty() {
                            emitted = Some(KeycastKeyEvent::from_combo_str(&combo));
                            self.chord_emitted = true;
                        }
                    } else if self.pending_single_mod_vk == Some(vk)
                        && matches!(filter_mode, "with_single_modifiers" | "all_keys")
                    {
                        let name = modifier_canonical_name(vk);
                        if !name.is_empty() {
                            emitted = Some(KeycastKeyEvent {
                                tokens: vec![name.to_string()],
                                raw_key: name.to_string(),
                                is_shortcut: false,
                                is_single_modifier: true,
                                is_function_key: false,
                            });
                            self.chord_emitted = true;
                        }
                    }
                }

                if self.pending_single_mod_vk == Some(vk) {
                    self.pending_single_mod_vk = None;
                }
                if self.down_mod_sides == 0 {
                    self.combo_triggered = false;
                    self.chord_emitted = false;
                    self.peak_mod_chord_mask = 0;
                    self.pending_single_mod_vk = None;
                }
                return emitted;
            }

            // KeyDown：严格按 Windows 内核扫描码识别 AltGr 合成左 Ctrl（0x21D / 0x02xx），
            // 绝不误把 RDP / 软键盘 / 宏注入的正常 Ctrl 判成 AltGr
            if vk == VK_LCONTROL
                && is_synthetic_altgr_lctrl_scan_code(scan_code)
                && (self.down_mod_sides & SIDE_LCTRL) == 0
            {
                self.synthetic_altgr_lctrl = true;
                return None;
            }

            // 过滤长按修饰键 OS 自动连发重复
            if (self.down_mod_sides & side_bit) != 0 {
                return None;
            }

            self.record_mod_down(side_bit, now_ms);

            // 若是 AltGr 右 Alt 紧随合成左 Ctrl，不计入修饰组合（防止松手误报 Ctrl + Alt）
            let real_ctrl_down = (self.down_mod_sides & (SIDE_LCTRL | SIDE_RCTRL)) != 0;
            if vk == VK_RMENU && self.synthetic_altgr_lctrl && !real_ctrl_down {
                return None;
            }

            let mut cur_real_mask = self.effective_mod_mask(live_mod_mask);
            if self.synthetic_altgr_lctrl && !real_ctrl_down {
                cur_real_mask &= !APP_MOD_MASK_CTRL;
            }
            self.peak_mod_chord_mask |= cur_real_mask;

            if self.peak_mod_chord_mask.count_ones() == 1
                && !self.combo_triggered
                && !self.chord_emitted
            {
                self.pending_single_mod_vk = Some(vk);
            } else {
                self.pending_single_mod_vk = None;
            }
            return None;
        }

        // 非修饰键 KeyUp 无需回显
        if is_key_up {
            return None;
        }

        self.combo_triggered = true;
        self.pending_single_mod_vk = None;

        let eff_mask = self.effective_mod_mask(live_mod_mask);
        let has_ctrl = (eff_mask & APP_MOD_MASK_CTRL) != 0;
        let has_alt = (eff_mask & APP_MOD_MASK_ALT) != 0;
        let has_shift = (eff_mask & APP_MOD_MASK_SHIFT) != 0;
        let has_win = (eff_mask & APP_MOD_MASK_WIN) != 0;

        // 国际键盘纯 AltGr + 可打印字符解码（如德国/波兰键盘 AltGr+Q -> @、AltGr+E -> €）
        if self.is_pure_altgr(eff_mask) && is_printable_vk_for_altgr(vk) {
            if filter_mode != "all_keys" {
                return None;
            }
            if let Some(decoded) = decode_unicode(vk, scan_code, true, has_shift) {
                return Some(KeycastKeyEvent {
                    tokens: vec![decoded.clone()],
                    raw_key: decoded,
                    is_shortcut: false,
                    is_single_modifier: false,
                    is_function_key: false,
                });
            }
            return None;
        }

        let has_main_mod = has_ctrl || has_alt || has_win;
        let is_only_shift = has_shift && !has_main_mod;
        let is_letter = (b'A' as u32..=b'Z' as u32).contains(&vk);
        let is_digit = (b'0' as u32..=b'9' as u32).contains(&vk);
        let is_oem = (VK_OEM_1..=VK_OEM_3).contains(&vk) || (VK_OEM_4..=VK_OEM_8).contains(&vk);
        let standard_name = vk_to_standard_keycast_name(vk);

        // 分支 1：存在主命令修饰键 (Ctrl / Alt / Win) -> 明确组合快捷键
        if has_main_mod {
            let mut tokens = Vec::with_capacity(5);
            if has_ctrl {
                tokens.push("Ctrl".to_string());
            }
            if has_win {
                tokens.push("Win".to_string());
            }
            if has_alt {
                tokens.push("Alt".to_string());
            }
            if has_shift {
                tokens.push("Shift".to_string());
            }
            tokens.push(standard_name);
            let raw_key = tokens.join(" + ");
            return Some(KeycastKeyEvent {
                tokens,
                raw_key,
                is_shortcut: true,
                is_single_modifier: false,
                is_function_key: is_functional_vk(vk),
            });
        }

        // 分支 2：仅按住 Shift
        if is_only_shift {
            if is_action_functional_vk(vk) {
                let tokens = vec!["Shift".to_string(), standard_name];
                let raw_key = tokens.join(" + ");
                return Some(KeycastKeyEvent {
                    tokens,
                    raw_key,
                    is_shortcut: true,
                    is_single_modifier: false,
                    is_function_key: true,
                });
            }
            let suppress_shift_typing = filter_mode != "all_keys";
            if is_letter {
                if suppress_shift_typing {
                    return None;
                }
                return Some(KeycastKeyEvent {
                    tokens: vec![standard_name.clone()],
                    raw_key: standard_name,
                    is_shortcut: false,
                    is_single_modifier: false,
                    is_function_key: false,
                });
            }
            if is_digit || is_oem {
                if suppress_shift_typing {
                    return None;
                }
                let sym = decode_unicode(vk, scan_code, false, true).unwrap_or(standard_name);
                return Some(KeycastKeyEvent {
                    tokens: vec![sym.clone()],
                    raw_key: sym,
                    is_shortcut: false,
                    is_single_modifier: false,
                    is_function_key: false,
                });
            }
            if suppress_shift_typing {
                return None;
            }
            let tokens = vec!["Shift".to_string(), standard_name];
            let raw_key = tokens.join(" + ");
            return Some(KeycastKeyEvent {
                tokens,
                raw_key,
                is_shortcut: false,
                is_single_modifier: false,
                is_function_key: is_functional_vk(vk),
            });
        }

        // 分支 3：无任何修饰键
        if is_functional_vk(vk) {
            let is_typing_companion = matches!(
                vk,
                VK_SPACE | VK_BACK | VK_CAPITAL | VK_NUMLOCK | VK_SCROLL
            );
            let allowed = if filter_mode == "all_keys" {
                true
            } else if is_typing_companion {
                false
            } else {
                include_function_keys
                    && matches!(filter_mode, "smart_shortcuts" | "with_single_modifiers")
            };
            if !allowed {
                return None;
            }
            return Some(KeycastKeyEvent {
                tokens: vec![standard_name.clone()],
                raw_key: standard_name,
                is_shortcut: false,
                is_single_modifier: false,
                is_function_key: true,
            });
        }

        if filter_mode != "all_keys" {
            return None;
        }
        let ch = decode_unicode(vk, scan_code, false, false).unwrap_or(standard_name);
        Some(KeycastKeyEvent {
            tokens: vec![ch.clone()],
            raw_key: ch,
            is_shortcut: false,
            is_single_modifier: false,
            is_function_key: false,
        })
    }

    #[allow(clippy::too_many_arguments)]
    pub fn process_key(
        &mut self,
        vk: u32,
        scan_code: u32,
        is_key_up: bool,
        is_injected: bool,
        live_mod_mask: u8,
        now_ms: u64,
        filter_mode: &str,
        include_function_keys: bool,
    ) -> Option<KeycastKeyEvent> {
        self.process_key_with_decoder(
            vk,
            scan_code,
            is_key_up,
            is_injected,
            live_mod_mask,
            now_ms,
            filter_mode,
            include_function_keys,
            decode_unicode_key_win32,
        )
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn vk_mapping_covers_insert_printscreen_numpad_media_and_volume_keys() {
        assert_eq!(vk_to_standard_keycast_name(VK_INSERT), "Insert");
        assert_eq!(vk_to_standard_keycast_name(VK_SNAPSHOT), "PrintScreen");
        assert_eq!(vk_to_standard_keycast_name(VK_SCROLL), "ScrollLock");
        assert_eq!(vk_to_standard_keycast_name(VK_PAUSE), "Pause");
        assert_eq!(vk_to_standard_keycast_name(VK_NUMLOCK), "NumLock");
        assert_eq!(vk_to_standard_keycast_name(VK_APPS), "Menu");
        assert_eq!(vk_to_standard_keycast_name(VK_NUMPAD0), "Num0");
        assert_eq!(vk_to_standard_keycast_name(VK_NUMPAD9), "Num9");
        assert_eq!(vk_to_standard_keycast_name(VK_MULTIPLY), "*");
        assert_eq!(vk_to_standard_keycast_name(VK_VOLUME_MUTE), "VolumeMute");
        assert_eq!(vk_to_standard_keycast_name(VK_VOLUME_DOWN), "VolumeDown");
        assert_eq!(vk_to_standard_keycast_name(VK_VOLUME_UP), "VolumeUp");
        assert_eq!(vk_to_standard_keycast_name(VK_MEDIA_PREV_TRACK), "MediaPrev");
        assert_eq!(vk_to_standard_keycast_name(VK_MEDIA_NEXT_TRACK), "MediaNext");
        assert_eq!(vk_to_standard_keycast_name(VK_MEDIA_STOP), "MediaStop");
        assert_eq!(vk_to_standard_keycast_name(VK_MEDIA_PLAY_PAUSE), "PlayPause");
    }

    #[test]
    fn modifier_combo_keeps_prefix_without_polluting_three_key_shortcuts_and_filters_os_autorepeat() {
        let mut tracker = KeycastKeyboardTracker::new();
        let no_decode = |_: u32, _: u32, _: bool, _: bool| None;

        // 1. 真实三键组合 Ctrl + Shift + K：按下 Shift 时绝不抢发幽灵 "Ctrl + Shift"，仅在按 K 时发射 "Ctrl + Shift + K"
        assert!(
            tracker
                .process_key_with_decoder(
                    VK_LCONTROL,
                    0x1D,
                    false,
                    false,
                    APP_MOD_MASK_CTRL,
                    1000,
                    "smart_shortcuts",
                    false,
                    no_decode
                )
                .is_none()
        );
        // 长按左 Ctrl 的 OS 自动连发必须过滤
        assert!(
            tracker
                .process_key_with_decoder(
                    VK_LCONTROL,
                    0x1D,
                    false,
                    false,
                    APP_MOD_MASK_CTRL,
                    1040,
                    "smart_shortcuts",
                    false,
                    no_decode
                )
                .is_none()
        );
        assert!(
            tracker
                .process_key_with_decoder(
                    VK_LSHIFT,
                    0x2A,
                    false,
                    false,
                    APP_MOD_MASK_CTRL | APP_MOD_MASK_SHIFT,
                    1080,
                    "smart_shortcuts",
                    false,
                    no_decode
                )
                .is_none()
        );
        // 长按 Shift 自动连发继续过滤
        assert!(
            tracker
                .process_key_with_decoder(
                    VK_LSHIFT,
                    0x2A,
                    false,
                    false,
                    APP_MOD_MASK_CTRL | APP_MOD_MASK_SHIFT,
                    1120,
                    "smart_shortcuts",
                    false,
                    no_decode
                )
                .is_none()
        );
        let ev_k = tracker
            .process_key_with_decoder(
                b'K' as u32,
                0x25,
                false,
                false,
                APP_MOD_MASK_CTRL | APP_MOD_MASK_SHIFT,
                1140,
                "smart_shortcuts",
                false,
                no_decode,
            )
            .expect("Ctrl + Shift + K must emit");
        assert_eq!(ev_k.raw_key, "Ctrl + Shift + K");
        assert!(ev_k.is_shortcut);
        // 松开 Shift 与 Ctrl 不应补发多余胶囊
        assert!(
            tracker
                .process_key_with_decoder(
                    VK_LSHIFT,
                    0x2A,
                    true,
                    false,
                    APP_MOD_MASK_CTRL,
                    1180,
                    "smart_shortcuts",
                    false,
                    no_decode
                )
                .is_none()
        );
        assert!(
            tracker
                .process_key_with_decoder(
                    VK_LCONTROL,
                    0x1D,
                    true,
                    false,
                    0,
                    1200,
                    "smart_shortcuts",
                    false,
                    no_decode
                )
                .is_none()
        );

        // 2. 纯双修饰键组合（如切换输入法 Ctrl + Shift）：未按主键松手时保留前缀仅发射一次 "Ctrl + Shift"
        assert!(
            tracker
                .process_key_with_decoder(
                    VK_LCONTROL,
                    0x1D,
                    false,
                    false,
                    APP_MOD_MASK_CTRL,
                    1500,
                    "smart_shortcuts",
                    false,
                    no_decode
                )
                .is_none()
        );
        assert!(
            tracker
                .process_key_with_decoder(
                    VK_LSHIFT,
                    0x2A,
                    false,
                    false,
                    APP_MOD_MASK_CTRL | APP_MOD_MASK_SHIFT,
                    1530,
                    "smart_shortcuts",
                    false,
                    no_decode
                )
                .is_none()
        );
        let ev_chord = tracker
            .process_key_with_decoder(
                VK_LSHIFT,
                0x2A,
                true,
                false,
                APP_MOD_MASK_CTRL,
                1580,
                "smart_shortcuts",
                false,
                no_decode,
            )
            .expect("pure Ctrl + Shift chord must emit on release with prefix preserved");
        assert_eq!(ev_chord.raw_key, "Ctrl + Shift");
        assert!(ev_chord.is_shortcut);
        assert!(
            tracker
                .process_key_with_decoder(
                    VK_LCONTROL,
                    0x1D,
                    true,
                    false,
                    0,
                    1610,
                    "smart_shortcuts",
                    false,
                    no_decode
                )
                .is_none()
        );

        // 3. RDP/宏注入的普通左 Ctrl (scan_code=0x1D, is_injected=true) + Alt + T 绝不误判为 AltGr
        assert!(
            tracker
                .process_key_with_decoder(
                    VK_LCONTROL,
                    0x1D,
                    false,
                    true,
                    APP_MOD_MASK_CTRL,
                    2000,
                    "smart_shortcuts",
                    false,
                    no_decode
                )
                .is_none()
        );
        assert!(
            tracker
                .process_key_with_decoder(
                    VK_LMENU,
                    0x38,
                    false,
                    true,
                    APP_MOD_MASK_CTRL | APP_MOD_MASK_ALT,
                    2010,
                    "smart_shortcuts",
                    false,
                    no_decode
                )
                .is_none()
        );
        let ev_rdp = tracker
            .process_key_with_decoder(
                b'T' as u32,
                0x14,
                false,
                true,
                APP_MOD_MASK_CTRL | APP_MOD_MASK_ALT,
                2020,
                "smart_shortcuts",
                false,
                no_decode,
            )
            .expect("injected Ctrl + Alt + T must not be swallowed as AltGr");
        assert_eq!(ev_rdp.raw_key, "Ctrl + Alt + T");
    }

    #[test]
    fn altgr_decodes_international_char_in_all_keys_and_suppresses_fake_ctrl_alt_in_smart_mode() {
        let mut tracker = KeycastKeyboardTracker::new();
        let fake_de_altgr = |vk: u32, _sc: u32, altgr: bool, _shift: bool| {
            if altgr && vk == b'Q' as u32 {
                Some("@".to_string())
            } else {
                None
            }
        };

        // 1. Windows 合成左 Ctrl (scanCode = 0x21D) + 右 Alt
        assert!(
            tracker
                .process_key_with_decoder(
                    VK_LCONTROL,
                    ALTGR_SYNTHETIC_LCTRL_SCAN_CODE,
                    false,
                    true,
                    APP_MOD_MASK_CTRL,
                    2000,
                    "all_keys",
                    false,
                    fake_de_altgr
                )
                .is_none()
        );
        assert!(
            tracker
                .process_key_with_decoder(
                    VK_RMENU,
                    0x38,
                    false,
                    false,
                    APP_MOD_MASK_CTRL | APP_MOD_MASK_ALT,
                    2002,
                    "all_keys",
                    false,
                    fake_de_altgr
                )
                .is_none()
        );

        // 2. all_keys 下按下 Q 解码出 '@'
        let ev_all = tracker
            .process_key_with_decoder(
                b'Q' as u32,
                0x10,
                false,
                false,
                APP_MOD_MASK_CTRL | APP_MOD_MASK_ALT,
                2010,
                "all_keys",
                false,
                fake_de_altgr,
            )
            .expect("AltGr+Q should decode @ in all_keys");
        assert_eq!(ev_all.raw_key, "@");
        assert!(!ev_all.is_shortcut);

        // 3. smart_shortcuts 下按下 Q 静默（绝不误报 Ctrl + Alt + Q）
        assert!(
            tracker
                .process_key_with_decoder(
                    b'Q' as u32,
                    0x10,
                    false,
                    false,
                    APP_MOD_MASK_CTRL | APP_MOD_MASK_ALT,
                    2020,
                    "smart_shortcuts",
                    false,
                    fake_de_altgr
                )
                .is_none()
        );
    }

    #[test]
    fn legacy_config_without_dual_switches_hydrates_both_true() {
        let cfg = ConfigStore::new();
        let _ = cfg.set_value(
            "/keycast",
            json!({
                "enabled": true,
                "position": "bottom-right",
                "fontSize": 42
            }),
        );
        let s = hydrate_keycast_settings_from_config(&cfg);
        assert!(s.enabled);
        assert!(s.show_keyboard);
        assert!(s.show_mouse);
        assert_eq!(s.position, "bottom_right");
        assert_eq!(s.font_size, 42);
    }

    #[test]
    fn plugins_set_enabled_and_keycast_rpc_and_hotkey_stay_single_source_of_truth() {
        use crate::composition::{HostBootConfig, HostCompositionRoot};
        use t3k_extension_sdk::RpcRequest;
        use t3k_isolation::RuntimeNamespace;

        let ns = RuntimeNamespace::from_lookup(|k| {
            (k == "TOOLS3000_NAMESPACE").then(|| "kc_ssot_e2e".to_string())
        });
        let dir = std::env::temp_dir().join(format!("t3k_kc_ssot_{}", std::process::id()));
        let root = HostCompositionRoot::bootstrap(HostBootConfig::for_probe(ns, dir.clone()))
            .expect("bootstrap probe root");

        // 1. keycast.updateSettings 更新双开关、过滤模式与样式后应立即写盘 config_store
        let upd = root.dispatch_rpc(RpcRequest {
            method: "keycast.updateSettings".to_string(),
            trace_id: "kc-e2e-1".to_string(),
            payload: json!({
                "showKeyboard": false,
                "showMouse": true,
                "filterMode": "shortcuts_only",
                "backgroundColor": "#F8FAFC",
                "opacity": 92,
                "position": "bottom-right"
            }),
        });
        assert!(upd.ok);
        assert_eq!(root.config().get_value("/keycast/showKeyboard"), Some(json!(false)));
        assert_eq!(root.config().get_value("/keycast/showMouse"), Some(json!(true)));
        assert_eq!(root.config().get_value("/keycast/filterMode"), Some(json!("shortcuts_only")));
        assert_eq!(root.config().get_value("/keycast/backgroundColor"), Some(json!("#F8FAFC")));
        assert_eq!(root.config().get_value("/keycast/position"), Some(json!("bottom_right")));
        assert!(root.coordinator().is_keycast_mouse_wake_enabled());

        // 2. plugins.setEnabled("Keycast", false) 必须大小写不敏感同步 /keycast/enabled，保留子开关与 filterMode
        let dis = root.dispatch_rpc(RpcRequest {
            method: "plugins.setEnabled".to_string(),
            trace_id: "kc-e2e-2".to_string(),
            payload: json!({ "id": "Keycast", "enabled": false }),
        });
        assert!(dis.ok);
        assert_eq!(root.config().get_value("/plugins/keycast/enabled"), Some(json!(false)));
        assert_eq!(root.config().get_value("/keycast/enabled"), Some(json!(false)));
        let coord = root.coordinator();
        {
            let guard = coord.keycast_state().lock().unwrap();
            assert!(!guard.settings().enabled);
            assert!(!guard.settings().show_keyboard);
            assert!(guard.settings().show_mouse);
            assert_eq!(guard.settings().filter_mode, "shortcuts_only");
        }
        // 重新冷回灌亦绝不被 onlyShortcuts 篡改回 all_keys
        let rehydrated = hydrate_keycast_settings_from_config(root.config().as_ref());
        assert_eq!(rehydrated.filter_mode, "shortcuts_only");
        assert!(!rehydrated.enabled);
        assert!(!rehydrated.show_keyboard);
        assert!(rehydrated.show_mouse);
        assert!(!coord.is_keycast_mouse_wake_enabled());

        // 3. Toggle Keycast 全局热键应原子重新开启并写盘与更新 ledger
        toggle_keycast_from_hotkey(&coord);
        assert_eq!(root.config().get_value("/keycast/enabled"), Some(json!(true)));
        assert_eq!(root.config().get_value("/plugins/keycast/enabled"), Some(json!(true)));
        assert!(coord.ledger().snapshot().auxiliary_overlays.keycast_active);
        assert!(coord.is_keycast_mouse_wake_enabled());

        // 4. P3 Alt+拖拽坐标回写应实时落盘并更新 P1 状态
        handle_keycast_position_dragged_from_overlay(
            &coord,
            &json!({
                "position": "top_right",
                "hasCustomPosition": true,
                "customX": 1280,
                "customY": 96
            }),
        );
        assert_eq!(root.config().get_value("/keycast/hasCustomPosition"), Some(json!(true)));
        assert_eq!(root.config().get_value("/keycast/customX"), Some(json!(1280)));
        assert_eq!(root.config().get_value("/keycast/customY"), Some(json!(96)));
        assert_eq!(root.config().get_value("/keycast/position"), Some(json!("top_right")));

        // 5. PPT/WPS 幻灯片放映窗口豁免全屏游戏静默
        assert!(is_presentation_slideshow_window("screenClass", "POWERPNT.EXE"));
        assert!(is_presentation_slideshow_window("WPPFrameClass", "wpp.exe"));
        assert!(!is_presentation_slideshow_window("UnrealWindow", "Game.exe"));

        let _ = std::fs::remove_dir_all(&dir);
    }

    #[test]
    fn keycast_keyboard_worker_uses_wait_free_spsc_unpark_and_joins_cleanly() {
        use t3k_isolation::RuntimeNamespace;

        let worker = KeycastKeyboardWorker::new(false);
        // 1. 禁用态与敏感密码位必须 0 锁直接跳过入队
        worker.push_hook_sample(
            &KeyboardHookEvent {
                vk_code: b'A' as u32,
                now_tick_ms: 100,
                ..Default::default()
            },
            0,
        );
        assert!(worker.ring.is_empty());

        worker.set_enabled(true);
        worker.push_hook_sample(
            &KeyboardHookEvent {
                vk_code: b'A' as u32,
                now_tick_ms: 110,
                ..Default::default()
            },
            input_context_bits::SENSITIVE_PASSWORD_FIELD,
        );
        assert!(worker.ring.is_empty());

        // 2. 启动后台 t3k-kc-worker，推入 Ctrl+K 后经无锁 unpark() 唤醒并更新 KeycastStateMachine
        let settings = KeycastSettings {
            enabled: true,
            show_keyboard: true,
            ..Default::default()
        };
        let kc_state = Arc::new(Mutex::new(KeycastStateMachine::new(settings)));
        let fg_ctx = Arc::new(Mutex::new((0, "notepad.exe".to_string(), "Notepad".to_string())));
        let fg_fs = Arc::new(AtomicBool::new(false));
        let mut ns = RuntimeNamespace::from_lookup(|_| None);
        ns.prefix = format!("T3kKcWorker_{}", std::process::id());
        let reg = Arc::new(ManagedChildRegistry::new(
            ns,
            std::path::PathBuf::from("."),
            std::env::temp_dir(),
        ));
        reg.shutdown_all();
        let bridge = Arc::new(MessageBridge::new());
        worker.start(
            Arc::clone(&kc_state),
            fg_ctx,
            fg_fs,
            reg,
            bridge,
        );

        worker.push_hook_sample(
            &KeyboardHookEvent {
                vk_code: VK_LCONTROL,
                scan_code: 0x1D,
                is_key_up: false,
                live_logical_mod_mask: APP_MOD_MASK_CTRL,
                now_tick_ms: 1000,
                ..Default::default()
            },
            0,
        );
        worker.push_hook_sample(
            &KeyboardHookEvent {
                vk_code: b'K' as u32,
                scan_code: 0x25,
                is_key_up: false,
                live_logical_mod_mask: APP_MOD_MASK_CTRL,
                now_tick_ms: 1020,
                ..Default::default()
            },
            0,
        );

        let mut observed = false;
        for _ in 0..40 {
            if !kc_state.lock().unwrap().rows().is_empty() {
                observed = true;
                break;
            }
            std::thread::sleep(std::time::Duration::from_millis(15));
        }
        assert!(observed, "t3k-kc-worker 应消费 SPSC 采样并推送至 KeycastStateMachine");

        worker.stop(false);
        assert!(worker.join_handle.lock().unwrap().is_none());
    }
}
