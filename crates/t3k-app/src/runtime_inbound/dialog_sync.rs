//! `t3k-dialog` (`dialog_path_memory.json`) <-> `ConfigStore` (`/dialog/*`) 双向闭环同步 (`P0-31`)。
//!
//! 解决断链：
//! 1. 模块总开关 (`/plugins/dialogenhancer/enabled` / `/plugins/dialog_enhancer/enabled` / `/dialog/enabled`)；
//! 2. 右键收藏夹 / 黑名单 / 路径记忆 / 全局设置变更回写 `ConfigStore` 并刷新 Ribbon 与 `HotkeyManager`；
//! 3. `ConfigStore` `/dialog/*` 与 `/hotkeys/{Dialog Quick Jump, Dialog Inline Search}` 变更热推 `PathMemoryManager` 与活跃 `DialogWin32Host`。

use std::cell::Cell;
use std::path::Path;
use std::sync::Arc;

use serde_json::{Value, json};
use t3k_config::ConfigStore;
use t3k_dialog::path_memory::{DialogPersistHookFn, register_persist_hook_for_storage_path};
use t3k_extension_sdk::RpcRequest;
use t3k_hooks::HotkeyDef;
use t3k_hooks::constants::{HOTKEY_DIALOG_INLINE_SEARCH, HOTKEY_DIALOG_QUICK_JUMP};
use t3k_ipc::{HostEnvelope, MessageBridge, OutboundPriority};

use super::super::managed_registry::ResidentRole;
use super::super::runtime_wiring::P1RuntimeCoordinator;

thread_local! {
    static DIALOG_CFG_ECHO_ACTIVE: Cell<bool> = const { Cell::new(false) };
}

struct ScopedDialogSyncGuard;
impl ScopedDialogSyncGuard {
    fn try_enter() -> Option<Self> {
        DIALOG_CFG_ECHO_ACTIVE.with(|active| {
            if active.get() {
                None
            } else {
                active.set(true);
                Some(Self)
            }
        })
    }
}
impl Drop for ScopedDialogSyncGuard {
    fn drop(&mut self) {
        DIALOG_CFG_ECHO_ACTIVE.with(|active| active.set(false));
    }
}

fn sync_dialog_hotkey_in_manager(coord: &P1RuntimeCoordinator, hk_name: &str, raw_shortcut: &str) {
    let trimmed = raw_shortcut.trim();
    let def = if trimmed.is_empty() {
        HotkeyDef::default()
    } else {
        HotkeyDef::from_str_def(trimmed).unwrap_or_default()
    };
    if let Some(prev) = coord.hotkeys().snapshot_entry(hk_name)
        && prev.def != def
    {
        let _ = coord.hotkeys().rebind_hotkey(hk_name, def, false);
    }
}

fn write_memory_snapshot_to_config_store(
    cfg: &ConfigStore,
    coord: &P1RuntimeCoordinator,
    snap: &Value,
) {
    let Some(_guard) = ScopedDialogSyncGuard::try_enter() else {
        return;
    };
    let Some(obj) = snap.as_object() else {
        return;
    };
    for (k, v) in obj {
        let ptr = format!("/dialog/{k}");
        if cfg.get_value(&ptr).as_ref() != Some(v) {
            let _ = cfg.set_value(&ptr, v.clone());
        }
    }
    if let Some(en) = obj.get("enabled").and_then(Value::as_bool) {
        for ptr in [
            "/plugins/dialogenhancer/enabled",
            "/plugins/dialog_enhancer/enabled",
        ] {
            if cfg.get_value(ptr).and_then(|v| v.as_bool()) != Some(en) {
                let _ = cfg.set_value(ptr, json!(en));
            }
        }
    }
    if let Some(qj) = obj.get("quickJumpHotkey").and_then(Value::as_str) {
        let ptr = format!("/hotkeys/{HOTKEY_DIALOG_QUICK_JUMP}");
        if cfg.get_value(&ptr).and_then(|v| v.as_str().map(str::to_string))
            != Some(qj.to_string())
        {
            let _ = cfg.set_value(&ptr, json!(qj));
        }
        sync_dialog_hotkey_in_manager(coord, HOTKEY_DIALOG_QUICK_JUMP, qj);
    }
    if let Some(is_hk) = obj.get("inlineSearchHotkey").and_then(Value::as_str) {
        let ptr = format!("/hotkeys/{HOTKEY_DIALOG_INLINE_SEARCH}");
        if cfg.get_value(&ptr).and_then(|v| v.as_str().map(str::to_string))
            != Some(is_hk.to_string())
        {
            let _ = cfg.set_value(&ptr, json!(is_hk));
        }
        sync_dialog_hotkey_in_manager(coord, HOTKEY_DIALOG_INLINE_SEARCH, is_hk);
    }

    coord.notify_domain_sync("/dialog");
    coord.flush_persisted_config_now();
    if let Some(host) = coord.dialog_win32_host_lock().as_ref() {
        host.notify_config_changed();
    }
    if coord.registry().resident_pid(ResidentRole::GpuiHost).is_some() {
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::GpuiHost,
            &HostEnvelope::event("settings", "dialog:configChanged", snap.clone()),
            OutboundPriority::Normal,
        );
    }
}

fn push_config_store_dialog_to_module(
    cfg: &ConfigStore,
    bridge: &MessageBridge,
    coord: &P1RuntimeCoordinator,
    changed_key: &str,
) {
    let Some(_guard) = ScopedDialogSyncGuard::try_enter() else {
        return;
    };

    let mut patch = cfg
        .get_value("/dialog")
        .and_then(|v| v.as_object().cloned())
        .unwrap_or_default();

    // 同步插件总开关 & 热键键位到 /dialog/* 与 PathMemoryManager
    if changed_key == "/plugins/dialogenhancer/enabled"
        || changed_key == "/plugins/dialog_enhancer/enabled"
    {
        if let Some(en) = cfg.get_value(changed_key).and_then(|v| v.as_bool()) {
            patch.insert("enabled".to_string(), json!(en));
            let _ = cfg.set_value("/dialog/enabled", json!(en));
            let sibling = if changed_key == "/plugins/dialogenhancer/enabled" {
                "/plugins/dialog_enhancer/enabled"
            } else {
                "/plugins/dialogenhancer/enabled"
            };
            let _ = cfg.set_value(sibling, json!(en));
        }
    } else if (changed_key == "/dialog/enabled" || changed_key == "/dialog")
        && let Some(en) = patch.get("enabled").and_then(Value::as_bool)
    {
        let _ = cfg.set_value("/plugins/dialogenhancer/enabled", json!(en));
        let _ = cfg.set_value("/plugins/dialog_enhancer/enabled", json!(en));
    }

    let qj_ptr = format!("/hotkeys/{HOTKEY_DIALOG_QUICK_JUMP}");
    if changed_key == qj_ptr || changed_key == "*" {
        if let Some(qj) = cfg.get_value(&qj_ptr).and_then(|v| v.as_str().map(str::to_string)) {
            patch.insert("quickJumpHotkey".to_string(), json!(&qj));
            let _ = cfg.set_value("/dialog/quickJumpHotkey", json!(&qj));
            sync_dialog_hotkey_in_manager(coord, HOTKEY_DIALOG_QUICK_JUMP, &qj);
        }
    } else if changed_key == "/dialog/quickJumpHotkey"
        && let Some(qj) = patch.get("quickJumpHotkey").and_then(Value::as_str)
    {
        let _ = cfg.set_value(&qj_ptr, json!(qj));
        sync_dialog_hotkey_in_manager(coord, HOTKEY_DIALOG_QUICK_JUMP, qj);
    }

    let is_ptr = format!("/hotkeys/{HOTKEY_DIALOG_INLINE_SEARCH}");
    if changed_key == is_ptr || changed_key == "*" {
        if let Some(is_hk) = cfg.get_value(&is_ptr).and_then(|v| v.as_str().map(str::to_string)) {
            patch.insert("inlineSearchHotkey".to_string(), json!(&is_hk));
            let _ = cfg.set_value("/dialog/inlineSearchHotkey", json!(&is_hk));
            sync_dialog_hotkey_in_manager(coord, HOTKEY_DIALOG_INLINE_SEARCH, &is_hk);
        }
    } else if changed_key == "/dialog/inlineSearchHotkey"
        && let Some(is_hk) = patch.get("inlineSearchHotkey").and_then(Value::as_str)
    {
        let _ = cfg.set_value(&is_ptr, json!(is_hk));
        sync_dialog_hotkey_in_manager(coord, HOTKEY_DIALOG_INLINE_SEARCH, is_hk);
    }

    if let Some(favs) = patch.get("favorites").filter(|v| v.is_array()) {
        let _ = bridge.dispatch_sync(RpcRequest {
            method: "dialog.setFavorites".to_string(),
            trace_id: String::new(),
            payload: json!({ "favorites": favs }),
        });
    }
    if let Some(bl) = patch.get("blacklist").filter(|v| v.is_array()) {
        let _ = bridge.dispatch_sync(RpcRequest {
            method: "dialog.setBlacklist".to_string(),
            trace_id: String::new(),
            payload: json!({ "blacklist": bl }),
        });
    }

    if !patch.is_empty() {
        let _ = bridge.dispatch_sync(RpcRequest {
            method: "dialog.updateConfig".to_string(),
            trace_id: String::new(),
            payload: Value::Object(patch.clone()),
        });
    }

    if let Some(host) = coord.dialog_win32_host_lock().as_ref() {
        host.notify_config_changed();
    }
    if coord.registry().resident_pid(ResidentRole::GpuiHost).is_some() {
        let _ = coord.registry().send_resident_envelope(
            ResidentRole::GpuiHost,
            &HostEnvelope::event("settings", "dialog:configChanged", Value::Object(patch)),
            OutboundPriority::Normal,
        );
    }
}

/// 挂载 `dialog_path_memory.json` <-> `ConfigStore` 双向联动并执行冷启双向对齐。
pub(crate) fn attach_dialog_bidirectional_sync(
    cfg: Arc<ConfigStore>,
    bridge: Arc<MessageBridge>,
    coord: Arc<P1RuntimeCoordinator>,
    data_dir: &Path,
) {
    // 1. 冷启双向对齐：先补齐来自 dialog_path_memory.json 的 favorites/blacklist，再以 ConfigStore 权威覆写配置
    let fav_resp = bridge.dispatch_sync(RpcRequest {
        method: "dialog.getFavorites".to_string(),
        trace_id: String::new(),
        payload: json!({}),
    });
    if let Some(mem_favs) = fav_resp.data.filter(|v| v.is_array())
        && cfg
            .get_value("/dialog/favorites")
            .and_then(|v| v.as_array().map(|a| a.is_empty()))
            .unwrap_or(true)
    {
        let _ = cfg.set_value("/dialog/favorites", mem_favs);
    }
    let bl_resp = bridge.dispatch_sync(RpcRequest {
        method: "dialog.getBlacklist".to_string(),
        trace_id: String::new(),
        payload: json!({}),
    });
    if let Some(mem_bl) = bl_resp.data.filter(|v| v.is_array())
        && cfg
            .get_value("/dialog/blacklist")
            .and_then(|v| v.as_array().map(|a| a.is_empty()))
            .unwrap_or(true)
    {
        let _ = cfg.set_value("/dialog/blacklist", mem_bl);
    }

    push_config_store_dialog_to_module(&cfg, &bridge, &coord, "*");

    // 2. PathMemoryManager -> ConfigStore 持久化钩子（持 Weak 防 coordinator <-> dialog_module 引用环，由 ConfigStore 监听器保活 Arc）
    let cfg_mem = Arc::downgrade(&cfg);
    let coord_mem = Arc::downgrade(&coord);
    let mem_hook: DialogPersistHookFn = Arc::new(move |snap: &Value| {
        if let (Some(c), Some(co)) = (cfg_mem.upgrade(), coord_mem.upgrade()) {
            write_memory_snapshot_to_config_store(&c, &co, snap);
        }
    });
    let storage_path = data_dir.join("dialog_path_memory.json");
    register_persist_hook_for_storage_path(&storage_path, &mem_hook);

    // 3. ConfigStore -> PathMemoryManager + DialogWin32Host 热监听
    let cfg_watch = Arc::clone(&cfg);
    let qj_hk_ptr = format!("/hotkeys/{HOTKEY_DIALOG_QUICK_JUMP}");
    let is_hk_ptr = format!("/hotkeys/{HOTKEY_DIALOG_INLINE_SEARCH}");
    let _ = cfg.on_change(move |key: &str| {
        let _keep_alive = &mem_hook;
        if DIALOG_CFG_ECHO_ACTIVE.with(Cell::get) {
            return;
        }
        let is_dialog_key = key == "*"
            || key == "/dialog"
            || key.starts_with("/dialog/")
            || key == "/plugins/dialogenhancer/enabled"
            || key == "/plugins/dialog_enhancer/enabled"
            || key == qj_hk_ptr
            || key == is_hk_ptr;
        if is_dialog_key {
            push_config_store_dialog_to_module(&cfg_watch, &bridge, &coord, key);
        }
    });
}
