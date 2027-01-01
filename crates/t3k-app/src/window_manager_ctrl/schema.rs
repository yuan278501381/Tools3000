//! 窗口管理 (WindowKit) 单一事实源配置模型、双向 Schema v3 翻译与工作区条目归一化。
//!
//! 1:1 对齐 C++ 最后一个正式版 (`9eec225`) 的 `WindowKitController.cpp` 与 `WindowKitLayoutSupport.cpp`：
//! - 彻底消除 `/windowManager/...` 与 `/windowManager/settings/...` 双路径分裂；
//! - 内置 6 大 FancyZones 参数化模板 + 14 项默认热键 + 11 款 Alt 拖拽专业排除应用；
//! - 完整实现 UI Schema (`rowPercents`/`colPercents`/`cellMap`/`zones[].w/h` 0..100%)
//!   与 Rust `WindowKitConfig` Schema v3 (`rowWeights`/`colWeights`/`cellChildMap`/`zones[].width/height` 0..1.0)
//!   的双向无损翻译。

use std::collections::HashSet;

use serde_json::{Map, Value, json};
use t3k_config::{ConfigDomainSyncBridge, ConfigStore};
use t3k_logging::LogLevel;

/// 全部 14 项窗口管理具名全局热键定义：`(config_key, hotkey_reg_name, feature_key, action_name, default_binding)`。
pub const WINDOW_MANAGER_HOTKEY_SPECS: &[(&str, &str, &str, &str, &str)] = &[
    (
        "toggleAlwaysOnTop",
        "WindowKit: Toggle Always on Top",
        "alwaysOnTop",
        "toggle_always_on_top",
        "Ctrl+Win+T",
    ),
    (
        "moveNextZone",
        "WindowKit: Move Next Zone",
        "snapZones",
        "move_next_zone",
        "Win+Alt+Right",
    ),
    (
        "movePrevZone",
        "WindowKit: Move Prev Zone",
        "snapZones",
        "move_prev_zone",
        "Win+Alt+Left",
    ),
    (
        "restoreFromZone",
        "WindowKit: Restore From Zone",
        "snapZones",
        "restore_from_zone",
        "Win+Alt+Down",
    ),
    (
        "moveNextMonitor",
        "WindowKit: Move Next Monitor",
        "multiMonitor",
        "move_next_monitor",
        "Ctrl+Alt+Win+Right",
    ),
    (
        "rescueOffscreen",
        "WindowKit: Rescue Offscreen",
        "multiMonitor",
        "rescue_offscreen",
        "Ctrl+Win+G",
    ),
    (
        "minimizeToTray",
        "WindowKit: Minimize To Tray",
        "multiMonitor",
        "minimize_to_tray",
        "Ctrl+Win+Down",
    ),
    (
        "restoreAllTray",
        "WindowKit: Restore All Tray",
        "multiMonitor",
        "restore_all_tray",
        "Ctrl+Win+Shift+Down",
    ),
    (
        "opacityUp",
        "WindowKit: Opacity Up",
        "opacity",
        "opacity_up",
        "Ctrl+Win+Up",
    ),
    (
        "opacityDown",
        "WindowKit: Opacity Down",
        "opacity",
        "opacity_down",
        "Ctrl+Win+PageDown",
    ),
    (
        "opacityReset",
        "WindowKit: Opacity Reset",
        "opacity",
        "opacity_reset",
        "Ctrl+Win+0",
    ),
    (
        "openLayoutEditor",
        "WindowKit: Open Layout Editor",
        "snapZones",
        "open_layout_editor",
        "Win+Shift+~",
    ),
    (
        "openQuickSwitch",
        "WindowKit: Open Quick Switch",
        "quickSwitch",
        "open_quick_switch",
        "",
    ),
    (
        "openWorkspaceHub",
        "WindowKit: Open Workspace Hub",
        "workspaces",
        "open_workspace_hub",
        "Win+Ctrl+~",
    ),
];

/// 按配置键查具名热键注册名。
pub fn map_wm_config_key_to_hotkey_name(config_key: &str) -> Option<&'static str> {
    WINDOW_MANAGER_HOTKEY_SPECS
        .iter()
        .find(|(k, _, _, _, _)| *k == config_key)
        .map(|(_, reg, _, _, _)| *reg)
}

/// 按具名热键注册名反查配置键。
pub fn map_wm_hotkey_name_to_config_key(reg_name: &str) -> Option<&'static str> {
    WINDOW_MANAGER_HOTKEY_SPECS
        .iter()
        .find(|(_, reg, _, _, _)| *reg == reg_name)
        .map(|(k, _, _, _, _)| *k)
}

/// 旧版内置布局 ID 迁移映射（1:1 对齐 `WindowKitLayoutSupport.cpp`）。
pub fn map_legacy_builtin_layout_id(id: &str) -> &str {
    match id {
        "builtin-columns-2" | "preset_columns_2" | "preset_columns_3" => "template_columns",
        "builtin-priority-3"
        | "builtin-focus-split"
        | "preset_ultrawide_121"
        | "preset_priority_grid" => "template_priority_grid",
        "builtin-grid-2x2" | "preset_quad" => "template_grid",
        "preset_vertical_3" => "template_rows",
        _ => id,
    }
}

/// 构建 6 套内置参数化分屏模板（1:1 对齐 `WindowKitLayoutSupport::buildBuiltinZoneLayouts`）。
pub fn build_builtin_zone_layouts() -> Value {
    json!([
        {
            "id": "template_none",
            "name": "No layout",
            "type": "none",
            "builtin": true,
            "wheelSwitchEnabled": true,
            "templateKind": "none",
            "zoneCount": 0,
            "showSpacing": false,
            "gap": 0,
            "highlightDistance": 20,
            "defaultHorizontal": false,
            "defaultVertical": false
        },
        {
            "id": "template_focus",
            "name": "Focus",
            "type": "focus",
            "builtin": true,
            "wheelSwitchEnabled": true,
            "templateKind": "focus",
            "zoneCount": 3,
            "showSpacing": true,
            "gap": 16,
            "highlightDistance": 20,
            "defaultHorizontal": false,
            "defaultVertical": false
        },
        {
            "id": "template_columns",
            "name": "Columns",
            "type": "grid",
            "builtin": true,
            "wheelSwitchEnabled": true,
            "templateKind": "columns",
            "zoneCount": 3,
            "showSpacing": true,
            "gap": 16,
            "highlightDistance": 20,
            "defaultHorizontal": false,
            "defaultVertical": false,
            "rows": 1,
            "columns": 3,
            "rowPercents": [100],
            "colPercents": [33.3, 33.4, 33.3],
            "cellMap": [[0, 1, 2]]
        },
        {
            "id": "template_rows",
            "name": "Rows",
            "type": "grid",
            "builtin": true,
            "wheelSwitchEnabled": true,
            "templateKind": "rows",
            "zoneCount": 3,
            "showSpacing": true,
            "gap": 16,
            "highlightDistance": 20,
            "defaultHorizontal": false,
            "defaultVertical": true,
            "rows": 3,
            "columns": 1,
            "rowPercents": [33.3, 33.4, 33.3],
            "colPercents": [100],
            "cellMap": [[0], [1], [2]]
        },
        {
            "id": "template_grid",
            "name": "Grid",
            "type": "grid",
            "builtin": true,
            "wheelSwitchEnabled": true,
            "templateKind": "grid",
            "zoneCount": 4,
            "showSpacing": true,
            "gap": 16,
            "highlightDistance": 20,
            "defaultHorizontal": false,
            "defaultVertical": false,
            "rows": 2,
            "columns": 2,
            "rowPercents": [50, 50],
            "colPercents": [50, 50],
            "cellMap": [[0, 1], [2, 3]]
        },
        {
            "id": "template_priority_grid",
            "name": "Priority Grid",
            "type": "grid",
            "builtin": true,
            "wheelSwitchEnabled": true,
            "templateKind": "priority_grid",
            "zoneCount": 3,
            "showSpacing": true,
            "gap": 16,
            "highlightDistance": 20,
            "defaultHorizontal": true,
            "defaultVertical": false,
            "rows": 1,
            "columns": 3,
            "rowPercents": [100],
            "colPercents": [25, 50, 25],
            "cellMap": [[0, 1, 2]]
        }
    ])
}

/// 构建窗口管理完整默认配置（1:1 对齐 `WindowKitController::buildDefaultSettingsJson`）。
pub fn build_default_window_manager_settings() -> Value {
    json!({
        "features": {
            "snapZones": false,
            "workspaces": false,
            "quickSwitch": false,
            "alwaysOnTop": false,
            "opacity": false,
            "altDrag": false,
            "focusBorder": false,
            "multiMonitor": false
        },
        "snapZones": {
            "triggerMode": "shift",
            "edgeThresholdPx": 20,
            "spanMultipleZones": true,
            "showZoneNumbers": true,
            "zoneGap": 16,
            "overlayOpacity": 70,
            "rememberLastZone": true,
            "restoreOriginalSize": true,
            "perVirtualDesktop": false,
            "showOnAllMonitors": false,
            "scrollWheelSwitchLayout": true,
            "overrideWinArrows": false,
            "moveByPosition": false,
            "activeLayoutId": "template_priority_grid",
            "excludedApps": [],
            "layouts": build_builtin_zone_layouts(),
            "monitorBindings": {}
        },
        "workspaces": {
            "minimizeUnrelated": false,
            "unrelatedAction": "keep",
            "items": []
        },
        "quickSwitch": {
            "replaceAltTab": true,
            "sameAppEnabled": false,
            "sameAppHotkey": "Alt+`",
            "currentMonitorOnly": false,
            "currentDesktopOnly": true,
            "showPreview": true,
            "previewInDesktopPosition": false,
            "showNumbers": true,
            "showAppNames": false,
            "largeIcons": true,
            "visibleBorders": true,
            "density": "comfortable",
            "enablePinyinSearch": true,
            "rememberBounds": true,
            "listWidthRatio": 0.34,
            "customMonitorId": ""
        },
        "alwaysOnTop": {
            "showBorder": true,
            "borderThickness": 2,
            "borderColor": "#0ea5e9"
        },
        "opacity": {
            "stepPercent": 10,
            "minPercent": 25,
            "wheelOnTitlebar": true
        },
        "altDrag": {
            "modifier": "alt",
            "snapToZones": true,
            "snapToEdges": true,
            "excludedApps": [
                "blender.exe", "photoshop.exe", "acad.exe", "revit.exe", "maya.exe",
                "3dsmax.exe", "houdini.exe", "mstsc.exe", "vmware.exe", "cs2.exe", "dota2.exe"
            ]
        },
        "focusBorder": {
            "thickness": 2,
            "color": "#8b5cf6",
            "cornerRadius": 10
        },
        "multiMonitor": {
            "centerNewWindows": false,
            "enableTrayMinimize": true
        },
        "hotkeys": {
            "toggleAlwaysOnTop": "Ctrl+Win+T",
            "moveNextZone": "Win+Alt+Right",
            "movePrevZone": "Win+Alt+Left",
            "restoreFromZone": "Win+Alt+Down",
            "moveNextMonitor": "Ctrl+Alt+Win+Right",
            "rescueOffscreen": "Ctrl+Win+G",
            "minimizeToTray": "Ctrl+Win+Down",
            "restoreAllTray": "Ctrl+Win+Shift+Down",
            "opacityUp": "Ctrl+Win+Up",
            "opacityDown": "Ctrl+Win+PageDown",
            "opacityReset": "Ctrl+Win+0",
            "openLayoutEditor": "Win+Shift+~",
            "openQuickSwitch": "",
            "openWorkspaceHub": "Win+Ctrl+~"
        }
    })
}

/// 判断是否启用了总开关且至少启用了 1 项窗口管理子功能。
pub fn has_any_active_feature(master_enabled: bool, settings: &Value) -> bool {
    if !master_enabled {
        return false;
    }
    settings
        .get("features")
        .and_then(Value::as_object)
        .map(|f| f.values().any(|v| v.as_bool().unwrap_or(false)))
        .unwrap_or(false)
}

fn strip_nulls_from_value(val: &mut Value) {
    match val {
        Value::Object(map) => {
            map.retain(|_, v| !v.is_null());
            for v in map.values_mut() {
                strip_nulls_from_value(v);
            }
        }
        Value::Array(arr) => {
            for item in arr {
                strip_nulls_from_value(item);
            }
        }
        _ => {}
    }
}

/// RFC 7396 支持删除/重置语义的递归深合并 JSON 对象（`null` 删除键，数组与标量整体替换）。
pub fn deep_merge_json(dst: &mut Value, src: &Value) {
    match (dst, src) {
        (Value::Object(d_map), Value::Object(s_map)) => {
            for (k, v) in s_map {
                if v.is_null() {
                    d_map.remove(k);
                } else if v.is_object() {
                    let entry = d_map.entry(k.clone()).or_insert_with(|| json!({}));
                    if !entry.is_object() {
                        *entry = json!({});
                    }
                    deep_merge_json(entry, v);
                } else {
                    let mut cloned = v.clone();
                    strip_nulls_from_value(&mut cloned);
                    d_map.insert(k.clone(), cloned);
                }
            }
        }
        (dst_slot, other) => {
            let mut cloned = other.clone();
            strip_nulls_from_value(&mut cloned);
            *dst_slot = cloned;
        }
    }
}

/// 规范化加载后的 `snapZones` 配置（迁移旧内置 ID、补齐缺省内置模板、清理失效绑定）。
pub fn normalize_snap_zones_settings(sz: &mut Value, prune_stale_layout_refs: bool) {
    let Some(obj) = sz.as_object_mut() else {
        return;
    };
    if let Some(active) = obj.get("activeLayoutId").and_then(Value::as_str) {
        let mapped = map_legacy_builtin_layout_id(active);
        if mapped != active {
            obj.insert("activeLayoutId".to_string(), json!(mapped));
        }
    }
    if let Some(bindings) = obj.get_mut("monitorBindings").and_then(Value::as_object_mut) {
        for v in bindings.values_mut() {
            if let Some(s) = v.as_str() {
                let mapped = map_legacy_builtin_layout_id(s);
                if mapped != s {
                    *v = json!(mapped);
                }
            }
        }
    }

    // 保留全部自定义布局，合并缺失的内置模板（若用户提交了完整空 layouts 数组则仅在初始化缺失时补齐）
    if !obj.get("layouts").is_some_and(Value::is_array) {
        obj.insert("layouts".to_string(), build_builtin_zone_layouts());
    }
    let valid_ids: HashSet<String> = obj
        .get("layouts")
        .and_then(Value::as_array)
        .map(|arr| {
            arr.iter()
                .filter_map(|l| l.get("id").and_then(Value::as_str).map(String::from))
                .collect()
        })
        .unwrap_or_default();

    if prune_stale_layout_refs && !valid_ids.is_empty() {
        if let Some(bindings) = obj.get_mut("monitorBindings").and_then(Value::as_object_mut) {
            bindings.retain(|_, v| {
                v.as_str()
                    .map(|id| valid_ids.contains(id))
                    .unwrap_or(false)
            });
        }
        let active_ok = obj
            .get("activeLayoutId")
            .and_then(Value::as_str)
            .map(|id| valid_ids.contains(id))
            .unwrap_or(false);
        if !active_ok {
            let fallback = obj
                .get("layouts")
                .and_then(Value::as_array)
                .and_then(|arr| {
                    arr.iter()
                        .find(|l| l.get("type").and_then(Value::as_str) != Some("none"))
                        .or_else(|| arr.first())
                        .and_then(|l| l.get("id").and_then(Value::as_str))
                        .map(String::from)
                })
                .unwrap_or_else(|| "template_priority_grid".to_string());
            obj.insert("activeLayoutId".to_string(), json!(fallback));
        }
    }
}

/// 从 `ConfigStore` 读取归一化后的 `(enabled, settings)` 单一事实源。
///
/// 合并优先级：`defaults` <- 旧顶层 `/windowManager/<section>` <- 权威 `/windowManager/settings/<section>`，
/// 确保既有用户旧配置无损继承且 GPUI 新改动永远胜出，彻底根治双路径覆盖。
pub fn load_normalized_wm_state(cfg: &ConfigStore) -> (bool, Value) {
    let raw = cfg.get_value("/windowManager").unwrap_or_else(|| json!({}));
    let enabled = raw
        .get("enabled")
        .and_then(Value::as_bool)
        .or_else(|| {
            cfg.get_value("/plugins/window_manager/enabled")
                .and_then(|v| v.as_bool())
        })
        .unwrap_or(false);

    let mut merged = build_default_window_manager_settings();
    const SECTIONS: &[&str] = &[
        "features",
        "snapZones",
        "workspaces",
        "quickSwitch",
        "alwaysOnTop",
        "opacity",
        "altDrag",
        "focusBorder",
        "multiMonitor",
        "hotkeys",
    ];
    if let Some(root_obj) = raw.as_object() {
        for &sec in SECTIONS {
            if let Some(v) = root_obj.get(sec)
                && v.is_object()
                && let Some(dst) = merged.get_mut(sec)
            {
                deep_merge_json(dst, v);
            }
        }
        if let Some(settings_obj) = root_obj.get("settings").and_then(Value::as_object) {
            for (k, v) in settings_obj {
                if let Some(dst) = merged.get_mut(k) {
                    deep_merge_json(dst, v);
                } else if let Some(m) = merged.as_object_mut() {
                    m.insert(k.clone(), v.clone());
                }
            }
        }
        // 若旧顶层 `/windowManager/workspaces/items` 有数据但 `/windowManager/settings/workspaces/items` 为空，无损并入
        let settings_ws_empty = raw
            .pointer("/settings/workspaces/items")
            .and_then(Value::as_array)
            .is_none_or(Vec::is_empty);
        if settings_ws_empty
            && let Some(legacy_items) = raw
                .pointer("/workspaces/items")
                .and_then(Value::as_array)
            && !legacy_items.is_empty()
            && let Some(ws_obj) = merged.get_mut("workspaces").and_then(Value::as_object_mut)
        {
            ws_obj.insert("items".to_string(), Value::Array(legacy_items.clone()));
        }
    }

    if let Some(sz) = merged.get_mut("snapZones") {
        normalize_snap_zones_settings(sz, false);
    }

    (enabled, merged)
}

/// 将归一化后的 `(enabled, settings)` 原子写回 `ConfigStore` 单一事实源。
///
/// 统一持久化到 `/windowManager`（包含 `enabled` 与 `settings`），并同步 `/plugins/window_manager/enabled`
/// 与 `/hotkeys/WindowKit: Open Workspace Hub`，清理分裂的旧顶层重复分支，避免任何读/写错位。
pub fn persist_normalized_wm_state(
    cfg: &ConfigStore,
    sync: Option<&ConfigDomainSyncBridge>,
    enabled: bool,
    settings: &Value,
) -> Result<(), String> {
    let payload = json!({
        "enabled": enabled,
        "settings": settings,
    });
    cfg.set_value("/windowManager", payload)?;
    let _ = cfg.set_value("/plugins/window_manager/enabled", json!(enabled));
    if let Some(hub_hk) = settings
        .pointer("/hotkeys/openWorkspaceHub")
        .and_then(Value::as_str)
    {
        let _ = cfg.set_value("/hotkeys/WindowKit: Open Workspace Hub", json!(hub_hk));
        if let Some(s) = sync {
            s.on_config_key_changed("/hotkeys/WindowKit: Open Workspace Hub");
        }
    }
    if let Some(s) = sync {
        s.on_config_key_changed("/windowManager");
    }
    Ok(())
}

/// 强调色名 -> 十六进制色值解析（1:1 对齐 C++ `resolveAccentHex`）。
pub fn resolve_accent_hex(accent_name: &str) -> String {
    let trimmed = accent_name.trim();
    if trimmed.len() == 7 && trimmed.starts_with('#') {
        return trimmed.to_string();
    }
    match trimmed.to_ascii_lowercase().as_str() {
        "violet" | "purple" => "#8B5CF6".to_string(),
        "cyan" | "teal" => "#06B6D4".to_string(),
        "amber" | "orange" => "#F59E0B".to_string(),
        "mint" | "green" | "emerald" => "#10B981".to_string(),
        "coral" | "rose" | "red" => "#F43F5E".to_string(),
        _ => "#3B82F6".to_string(),
    }
}

/// 将 UI 格式的分屏布局翻译为 Rust `t3k-window-manager` Schema v3 `ZoneLayout` 格式。
pub fn translate_ui_layout_to_rust(ui_layout: &Value) -> Value {
    let Some(obj) = ui_layout.as_object() else {
        return json!({});
    };
    let id = obj
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if id.is_empty() {
        return json!({});
    }
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(&id)
        .to_string();
    let kind = obj
        .get("type")
        .or_else(|| obj.get("layoutType"))
        .and_then(Value::as_str)
        .unwrap_or("grid")
        .to_ascii_lowercase();
    let built_in = obj
        .get("builtIn")
        .or_else(|| obj.get("builtin"))
        .and_then(Value::as_bool)
        .unwrap_or_else(|| id.starts_with("template_"));

    let mut out = Map::new();
    out.insert("id".to_string(), json!(id));
    out.insert("name".to_string(), json!(name));
    out.insert("type".to_string(), json!(kind));
    out.insert("builtIn".to_string(), json!(built_in));
    out.insert(
        "wheelSwitchEnabled".to_string(),
        json!(
            obj.get("wheelSwitchEnabled")
                .and_then(Value::as_bool)
                .unwrap_or(true)
        ),
    );
    for copy_key in [
        "templateKind",
        "zoneCount",
        "showSpacing",
        "gap",
        "highlightDistance",
        "hotkeyDigit",
        "defaultHorizontal",
        "defaultVertical",
    ] {
        if let Some(v) = obj.get(copy_key) {
            out.insert(copy_key.to_string(), v.clone());
        }
    }

    if kind == "none" || kind == "focus" {
        return Value::Object(out);
    }

    if kind == "canvas" {
        let mut zones = Vec::new();
        if let Some(arr) = obj.get("zones").and_then(Value::as_array) {
            for (seq, z) in arr.iter().enumerate() {
                let Some(zo) = z.as_object() else { continue };
                let mut x = zo.get("x").and_then(Value::as_f64).unwrap_or(0.0);
                let mut y = zo.get("y").and_then(Value::as_f64).unwrap_or(0.0);
                let mut w = zo
                    .get("width")
                    .or_else(|| zo.get("w"))
                    .and_then(Value::as_f64)
                    .unwrap_or(50.0);
                let mut h = zo
                    .get("height")
                    .or_else(|| zo.get("h"))
                    .and_then(Value::as_f64)
                    .unwrap_or(100.0);
                if w > 1.0 || h > 1.0 || x > 1.0 || y > 1.0 {
                    x /= 100.0;
                    y /= 100.0;
                    w /= 100.0;
                    h /= 100.0;
                }
                let index = zo
                    .get("index")
                    .or_else(|| zo.get("id"))
                    .and_then(Value::as_u64)
                    .map(|n| n as usize)
                    .unwrap_or(seq);
                zones.push(json!({
                    "index": index,
                    "x": x.clamp(0.0, 0.99),
                    "y": y.clamp(0.0, 0.99),
                    "width": w.clamp(0.01, 1.0),
                    "height": h.clamp(0.01, 1.0),
                }));
            }
        }
        out.insert("zones".to_string(), Value::Array(zones));
        return Value::Object(out);
    }

    // Grid 布局：支持 rowPercents/rowWeights、colPercents/colWeights、cellMap/cellChildMap
    let rows = obj
        .get("rows")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .clamp(1, 16) as usize;
    let cols = obj
        .get("columns")
        .or_else(|| obj.get("cols"))
        .and_then(Value::as_u64)
        .unwrap_or(2)
        .clamp(1, 16) as usize;
    out.insert("rows".to_string(), json!(rows));
    out.insert("columns".to_string(), json!(cols));

    let normalize_weights = |primary: Option<&Value>, fallback: Option<&Value>, count: usize| -> Value {
        if let Some(arr) = primary.or(fallback).and_then(Value::as_array)
            && arr.len() == count
        {
            let vals: Vec<f64> = arr
                .iter()
                .map(|v| v.as_f64().unwrap_or(1.0).max(0.1))
                .collect();
            return Value::Array(vals.into_iter().map(|n| json!(n)).collect());
        }
        let unit = 100.0 / (count.max(1) as f64);
        Value::Array((0..count).map(|_| json!(unit)).collect())
    };
    out.insert(
        "rowWeights".to_string(),
        normalize_weights(obj.get("rowWeights"), obj.get("rowPercents"), rows),
    );
    out.insert(
        "colWeights".to_string(),
        normalize_weights(obj.get("colWeights"), obj.get("colPercents"), cols),
    );
    if let Some(cmap) = obj.get("cellChildMap").or_else(|| obj.get("cellMap"))
        && cmap.is_array()
    {
        out.insert("cellChildMap".to_string(), cmap.clone());
    } else {
        let mut cell_map = Vec::with_capacity(rows);
        let mut seq = 0usize;
        for _ in 0..rows {
            let mut row = Vec::with_capacity(cols);
            for _ in 0..cols {
                row.push(json!(seq));
                seq += 1;
            }
            cell_map.push(Value::Array(row));
        }
        out.insert("cellChildMap".to_string(), Value::Array(cell_map));
    }

    Value::Object(out)
}

/// 将 Rust `t3k-window-manager` Schema v3 `ZoneLayout` 反向翻译回 UI 设置页格式（1:1 对齐 C++ `translateRustLayoutToUi`）。
pub fn translate_rust_layout_to_ui(rust_layout: &Value) -> Value {
    let Some(obj) = rust_layout.as_object() else {
        return json!({});
    };
    let id = obj
        .get("id")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();
    if id.is_empty() {
        return json!({});
    }
    let name = obj
        .get("name")
        .and_then(Value::as_str)
        .unwrap_or(&id)
        .to_string();
    let kind = obj
        .get("type")
        .and_then(Value::as_str)
        .unwrap_or("grid")
        .to_ascii_lowercase();
    let builtin = obj
        .get("builtIn")
        .or_else(|| obj.get("builtin"))
        .and_then(Value::as_bool)
        .unwrap_or_else(|| id.starts_with("template_"));

    let mut out = Map::new();
    out.insert("id".to_string(), json!(id));
    out.insert("name".to_string(), json!(name));
    out.insert("type".to_string(), json!(kind));
    out.insert("builtin".to_string(), json!(builtin));
    out.insert(
        "wheelSwitchEnabled".to_string(),
        json!(
            obj.get("wheelSwitchEnabled")
                .and_then(Value::as_bool)
                .unwrap_or(true)
        ),
    );
    for copy_key in [
        "templateKind",
        "zoneCount",
        "showSpacing",
        "gap",
        "highlightDistance",
        "defaultHorizontal",
        "defaultVertical",
    ] {
        if let Some(v) = obj.get(copy_key) {
            out.insert(copy_key.to_string(), v.clone());
        }
    }
    if let Some(d) = obj.get("hotkeyDigit").and_then(Value::as_i64)
        && (0..=9).contains(&d)
    {
        out.insert("hotkeyDigit".to_string(), json!(d));
    }

    if kind == "none" || kind == "focus" {
        return Value::Object(out);
    }

    if kind == "canvas" {
        let mut zones = Vec::new();
        if let Some(arr) = obj.get("zones").and_then(Value::as_array) {
            for (seq, z) in arr.iter().enumerate() {
                let Some(zo) = z.as_object() else { continue };
                let mut x = zo.get("x").and_then(Value::as_f64).unwrap_or(0.0);
                let mut y = zo.get("y").and_then(Value::as_f64).unwrap_or(0.0);
                let mut w = zo
                    .get("width")
                    .or_else(|| zo.get("w"))
                    .and_then(Value::as_f64)
                    .unwrap_or(0.5);
                let mut h = zo
                    .get("height")
                    .or_else(|| zo.get("h"))
                    .and_then(Value::as_f64)
                    .unwrap_or(1.0);
                if w <= 1.0 && h <= 1.0 {
                    x *= 100.0;
                    y *= 100.0;
                    w *= 100.0;
                    h *= 100.0;
                }
                let zid = zo
                    .get("index")
                    .or_else(|| zo.get("id"))
                    .and_then(Value::as_u64)
                    .map(|n| n as usize)
                    .unwrap_or(seq);
                zones.push(json!({
                    "id": zid,
                    "x": (x * 10.0).round() / 10.0,
                    "y": (y * 10.0).round() / 10.0,
                    "w": (w * 10.0).round() / 10.0,
                    "h": (h * 10.0).round() / 10.0,
                }));
            }
        }
        out.insert("zones".to_string(), Value::Array(zones));
        return Value::Object(out);
    }

    let rows = obj
        .get("rows")
        .and_then(Value::as_u64)
        .unwrap_or(1)
        .max(1) as usize;
    let cols = obj
        .get("columns")
        .and_then(Value::as_u64)
        .unwrap_or(2)
        .max(1) as usize;
    out.insert("rows".to_string(), json!(rows));
    out.insert("columns".to_string(), json!(cols));

    let normalize_to_100 = |arr_opt: Option<&Value>, count: usize| -> Value {
        if let Some(arr) = arr_opt.and_then(Value::as_array)
            && !arr.is_empty()
        {
            let sum: f64 = arr
                .iter()
                .filter_map(Value::as_f64)
                .filter(|&v| v > 0.0)
                .sum();
            if sum > 0.0 {
                let res: Vec<Value> = arr
                    .iter()
                    .map(|v| {
                        let n = v.as_f64().unwrap_or(1.0).max(1.0);
                        json!(((n / sum) * 1000.0).round() / 10.0)
                    })
                    .collect();
                return Value::Array(res);
            }
        }
        let unit = ((1000.0 / (count.max(1) as f64)).round()) / 10.0;
        Value::Array((0..count).map(|_| json!(unit)).collect())
    };
    out.insert(
        "rowPercents".to_string(),
        normalize_to_100(obj.get("rowWeights").or_else(|| obj.get("rowPercents")), rows),
    );
    out.insert(
        "colPercents".to_string(),
        normalize_to_100(obj.get("colWeights").or_else(|| obj.get("colPercents")), cols),
    );
    if let Some(cmap) = obj.get("cellChildMap").or_else(|| obj.get("cellMap")) {
        out.insert("cellMap".to_string(), cmap.clone());
    }
    Value::Object(out)
}

/// 将任意矩形对象归一化为 `{ x, y, w, h }`（兼容 `left/top/right/bottom` 与 `width/height`）。
pub fn normalize_rect_to_xywh(r: &Value) -> Value {
    let Some(obj) = r.as_object() else {
        return json!({ "x": 0, "y": 0, "w": 0, "h": 0 });
    };
    let left = obj
        .get("left")
        .or_else(|| obj.get("x"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let top = obj
        .get("top")
        .or_else(|| obj.get("y"))
        .and_then(Value::as_i64)
        .unwrap_or(0);
    let width = obj
        .get("w")
        .or_else(|| obj.get("width"))
        .and_then(Value::as_i64)
        .unwrap_or_else(|| obj.get("right").and_then(Value::as_i64).unwrap_or(left) - left)
        .max(0);
    let height = obj
        .get("h")
        .or_else(|| obj.get("height"))
        .and_then(Value::as_i64)
        .unwrap_or_else(|| obj.get("bottom").and_then(Value::as_i64).unwrap_or(top) - top)
        .max(0);
    json!({ "x": left, "y": top, "w": width, "h": height })
}

/// 将捕获到的单个工作区应用快照归一化为 UI 与启动引擎通用契约（1:1 对齐 C++ `normalizeWorkspaceAppForUi`）。
pub fn normalize_workspace_app_for_ui(w: &Value, seq: usize) -> Value {
    let process_name = w
        .get("processName")
        .and_then(Value::as_str)
        .unwrap_or("")
        .to_string();
    let app_name = w
        .get("appName")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(String::from)
        .unwrap_or_else(|| process_name.clone());
    let mut entry = Map::new();
    entry.insert(
        "id".to_string(),
        json!(
            w.get("id")
                .and_then(Value::as_str)
                .filter(|s| !s.is_empty())
                .map(String::from)
                .unwrap_or_else(|| format!("app_{}", seq + 1))
        ),
    );
    entry.insert(
        "entryKind".to_string(),
        json!(w.get("entryKind").and_then(Value::as_str).unwrap_or("app")),
    );
    entry.insert(
        "projectPath".to_string(),
        json!(w.get("projectPath").and_then(Value::as_str).unwrap_or("")),
    );
    entry.insert("appName".to_string(), json!(app_name));
    entry.insert(
        "exePath".to_string(),
        json!(w.get("exePath").and_then(Value::as_str).unwrap_or("")),
    );
    entry.insert("processName".to_string(), json!(process_name));
    entry.insert(
        "args".to_string(),
        json!(w.get("args").and_then(Value::as_str).unwrap_or("")),
    );
    entry.insert(
        "titleHint".to_string(),
        json!(
            w.get("titleHint")
                .or_else(|| w.get("title"))
                .and_then(Value::as_str)
                .unwrap_or("")
        ),
    );
    entry.insert(
        "aumid".to_string(),
        json!(w.get("aumid").and_then(Value::as_str).unwrap_or("")),
    );
    entry.insert(
        "iconDataUrl".to_string(),
        json!(w.get("iconDataUrl").and_then(Value::as_str).unwrap_or("")),
    );
    entry.insert(
        "monitorId".to_string(),
        json!(w.get("monitorId").and_then(Value::as_str).unwrap_or("")),
    );
    entry.insert(
        "monitorFriendly".to_string(),
        json!(
            w.get("monitorFriendly")
                .and_then(Value::as_str)
                .unwrap_or("")
        ),
    );
    entry.insert(
        "monitorOrientation".to_string(),
        json!(
            w.get("monitorOrientation")
                .and_then(Value::as_str)
                .unwrap_or("landscape")
        ),
    );
    entry.insert(
        "monitorIndex".to_string(),
        json!(w.get("monitorIndex").and_then(Value::as_u64).unwrap_or(0)),
    );
    entry.insert(
        "maximized".to_string(),
        json!(w.get("maximized").and_then(Value::as_bool).unwrap_or(false)),
    );
    entry.insert(
        "minimized".to_string(),
        json!(w.get("minimized").and_then(Value::as_bool).unwrap_or(false)),
    );
    entry.insert(
        "runAsAdmin".to_string(),
        json!(
            w.get("runAsAdmin")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        ),
    );
    entry.insert(
        "alwaysOnTop".to_string(),
        json!(
            w.get("alwaysOnTop")
                .and_then(Value::as_bool)
                .unwrap_or(false)
        ),
    );
    entry.insert(
        "opacityPercent".to_string(),
        json!(
            w.get("opacityPercent")
                .and_then(Value::as_u64)
                .unwrap_or(100)
        ),
    );
    if let Some(r) = w.get("rect").filter(|v| v.is_object()) {
        entry.insert("rect".to_string(), normalize_rect_to_xywh(r));
    }
    if let Some(rr) = w.get("relRect").filter(|v| v.is_object()) {
        entry.insert("relRect".to_string(), rr.clone());
    }
    if let Some(zi) = w.get("zoneIndex").and_then(Value::as_u64) {
        entry.insert("zoneIndex".to_string(), json!(zi));
    }
    if let Some(zis) = w.get("zoneIndices").filter(|v| v.is_array()) {
        entry.insert("zoneIndices".to_string(), zis.clone());
    }
    Value::Object(entry)
}

/// 将快照中的显示器列表归一化为 UI 舞台契约格式。
pub fn normalize_snapshot_monitors_for_ui(raw_monitors: Option<&Value>) -> Value {
    let mut out = Vec::new();
    let Some(arr) = raw_monitors.and_then(Value::as_array) else {
        return Value::Array(out);
    };
    for (i, m) in arr.iter().enumerate() {
        let Some(obj) = m.as_object() else { continue };
        let idx = i + 1;
        let rect = if let Some(r) = obj.get("rect") {
            normalize_rect_to_xywh(r)
        } else if let Some(r) = obj.get("physicalRect") {
            normalize_rect_to_xywh(r)
        } else {
            json!({
                "x": 0,
                "y": 0,
                "w": obj.get("width").and_then(Value::as_i64).unwrap_or(1920),
                "h": obj.get("height").and_then(Value::as_i64).unwrap_or(1080),
            })
        };
        let work = if let Some(wa) = obj.get("workArea") {
            normalize_rect_to_xywh(wa)
        } else if let Some(wr) = obj.get("workRect") {
            normalize_rect_to_xywh(wr)
        } else {
            rect.clone()
        };
        let id_str = obj
            .get("id")
            .and_then(Value::as_str)
            .map(String::from)
            .unwrap_or_else(|| format!("MONITOR-{idx}"));
        let dev_name = obj
            .get("deviceName")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| id_str.clone());
        out.push(json!({
            "id": id_str,
            "deviceName": dev_name,
            "name": obj
                .get("name")
                .or_else(|| obj.get("friendlyName"))
                .and_then(Value::as_str)
                .map(String::from)
                .unwrap_or_else(|| format!("Screen {idx}")),
            "width": rect.get("w").and_then(Value::as_i64).unwrap_or(1920),
            "height": rect.get("h").and_then(Value::as_i64).unwrap_or(1080),
            "rect": rect,
            "workArea": work,
            "dpi": obj.get("dpi").and_then(Value::as_u64).unwrap_or(96),
            "isPrimary": obj.get("isPrimary").and_then(Value::as_bool).unwrap_or(idx == 1),
        }));
    }
    Value::Array(out)
}

/// 构建发往 P3 `t3k-window-manager` 的精确 Schema v3 运行时配置载荷（1:1 对齐 C++ `buildRustRuntimePayloadLocked`）。
pub fn build_rust_runtime_payload(
    cfg: &ConfigStore,
    log_dir: &str,
    fullscreen_muted: bool,
    remote_muted: bool,
) -> Value {
    let (enabled, s) = load_normalized_wm_state(cfg);
    let theme = cfg.get_or("/general/theme", "system".to_string());
    let accent_color = resolve_accent_hex(&cfg.get_or("/general/accentColor", "blue".to_string()));
    let ui_lang = cfg.get_or("/general/language", "auto".to_string());
    let ui_scale = cfg
        .get_value("/general/uiScale")
        .and_then(|v| {
            v.as_str()
                .map(String::from)
                .or_else(|| v.as_f64().map(|n| n.to_string()))
        })
        .unwrap_or_else(|| "auto".to_string());
    let log_level = cfg.get_or("/general/logLevel", LogLevel::default().as_str().to_string());

    let features = s.get("features").cloned().unwrap_or_else(|| json!({}));
    let sz = s.get("snapZones").cloned().unwrap_or_else(|| json!({}));
    let qs = s.get("quickSwitch").cloned().unwrap_or_else(|| json!({}));
    let aot = s.get("alwaysOnTop").cloned().unwrap_or_else(|| json!({}));
    let op = s.get("opacity").cloned().unwrap_or_else(|| json!({}));
    let ad = s.get("altDrag").cloned().unwrap_or_else(|| json!({}));
    let fb = s.get("focusBorder").cloned().unwrap_or_else(|| json!({}));
    let mm = s.get("multiMonitor").cloned().unwrap_or_else(|| json!({}));
    let ws = s.get("workspaces").cloned().unwrap_or_else(|| json!({}));

    let sanitize_str_list = |arr_opt: Option<&Value>| -> Value {
        let items: Vec<Value> = arr_opt
            .and_then(Value::as_array)
            .map(|a| {
                a.iter()
                    .filter_map(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                    .map(|s| json!(s))
                    .collect()
            })
            .unwrap_or_default();
        Value::Array(items)
    };
    let snap_excluded = sanitize_str_list(sz.get("excludedApps"));
    let alt_drag_excluded = sanitize_str_list(ad.get("excludedApps"));

    // 转换 SnapZones 布局列表为 Rust Schema v3 格式
    let mut rust_layouts = Vec::new();
    let mut first_layout_id = "template_priority_grid".to_string();
    if let Some(arr) = sz.get("layouts").and_then(Value::as_array) {
        for l in arr {
            let translated = translate_ui_layout_to_rust(l);
            if let Some(lid) = translated.get("id").and_then(Value::as_str)
                && !lid.is_empty()
            {
                if rust_layouts.is_empty()
                    && translated.get("type").and_then(Value::as_str) != Some("none")
                {
                    first_layout_id = lid.to_string();
                }
                rust_layouts.push(translated);
            }
        }
    }
    let active_layout_id = sz
        .get("activeLayoutId")
        .and_then(Value::as_str)
        .filter(|s| !s.trim().is_empty())
        .map(String::from)
        .unwrap_or(first_layout_id);

    let mut trigger_mode = sz
        .get("triggerMode")
        .and_then(Value::as_str)
        .unwrap_or("shift")
        .to_string();
    if trigger_mode == "edge" {
        trigger_mode = "top_edge".to_string();
    }
    let overlay_opacity_pct = sz
        .get("overlayOpacity")
        .and_then(Value::as_f64)
        .unwrap_or(70.0);
    let highlight_opacity = ((overlay_opacity_pct / 100.0) * 0.45).clamp(0.08, 0.80);

    let mut rust_qs = json!({
        "replaceAltTab": qs.get("replaceAltTab").and_then(Value::as_bool).unwrap_or(true),
        "sameAppEnabled": qs.get("sameAppEnabled").and_then(Value::as_bool).unwrap_or(false),
        "sameAppHotkey": qs.get("sameAppHotkey").and_then(Value::as_str).unwrap_or("Alt+`"),
        "showLivePreview": qs.get("showPreview").and_then(Value::as_bool).unwrap_or(true),
        "previewInDesktopPosition": qs.get("previewInDesktopPosition").and_then(Value::as_bool).unwrap_or(false),
        "showAllMonitors": !qs.get("currentMonitorOnly").and_then(Value::as_bool).unwrap_or(false),
        "currentDesktopOnly": qs.get("currentDesktopOnly").and_then(Value::as_bool).unwrap_or(true),
        "showProcessBadge": true,
        "showAppNames": qs.get("showAppNames").and_then(Value::as_bool).unwrap_or(false),
        "showNumbers": qs.get("showNumbers").and_then(Value::as_bool).unwrap_or(true),
        "density": qs.get("density").and_then(Value::as_str).unwrap_or("comfortable"),
        "largeIcons": qs.get("largeIcons").and_then(Value::as_bool).unwrap_or(true),
        "visibleBorders": qs.get("visibleBorders").and_then(Value::as_bool).unwrap_or(true),
        "enablePinyinSearch": qs.get("enablePinyinSearch").and_then(Value::as_bool).unwrap_or(true),
        "includeMinimized": true,
        "rememberBounds": qs.get("rememberBounds").and_then(Value::as_bool).unwrap_or(true),
        "listWidthRatio": qs.get("listWidthRatio").and_then(Value::as_f64).unwrap_or(0.34),
        "customMonitorId": qs.get("customMonitorId").and_then(Value::as_str).unwrap_or(""),
    });
    if let Some(obj) = rust_qs.as_object_mut() {
        for opt_k in ["customWidthDip", "customHeightDip", "customRelRect"] {
            if let Some(v) = qs.get(opt_k)
                && !v.is_null()
            {
                obj.insert(opt_k.to_string(), v.clone());
            }
        }
    }

    json!({
        "schemaVersion": 3,
        "enabled": enabled,
        "fullscreenMuted": fullscreen_muted,
        "remoteMuted": remote_muted,
        "theme": theme,
        "accentColor": accent_color,
        "uiLang": ui_lang,
        "uiScale": ui_scale,
        "logDir": log_dir,
        "logLevel": log_level,
        "excludedApps": [],
        "features": features,
        "quickSwitch": rust_qs,
        "snapZones": {
            "triggerMode": trigger_mode,
            "edgeThresholdPx": sz.get("edgeThresholdPx").and_then(Value::as_i64).unwrap_or(20),
            "zoneGap": sz.get("zoneGap").and_then(Value::as_i64).unwrap_or(16),
            "highlightOpacity": highlight_opacity,
            "showZoneNumbers": sz.get("showZoneNumbers").and_then(Value::as_bool).unwrap_or(true),
            "allowMultiZoneSpan": sz.get("spanMultipleZones").and_then(Value::as_bool).unwrap_or(true),
            "rememberLastZone": sz.get("rememberLastZone").and_then(Value::as_bool).unwrap_or(true),
            "restoreOriginalSize": sz.get("restoreOriginalSize").and_then(Value::as_bool).unwrap_or(true),
            "perVirtualDesktop": sz.get("perVirtualDesktop").and_then(Value::as_bool).unwrap_or(false),
            "showOnAllMonitors": sz.get("showOnAllMonitors").and_then(Value::as_bool).unwrap_or(false),
            "scrollWheelSwitchLayout": sz.get("scrollWheelSwitchLayout").and_then(Value::as_bool).unwrap_or(true),
            "overrideWinArrows": sz.get("overrideWinArrows").and_then(Value::as_bool).unwrap_or(false),
            "moveByPosition": sz.get("moveByPosition").and_then(Value::as_bool).unwrap_or(false),
            "excludedApps": snap_excluded,
            "activeLayoutId": active_layout_id,
            "monitorBindings": sz.get("monitorBindings").cloned().unwrap_or_else(|| json!({})),
            "layouts": rust_layouts
        },
        "alwaysOnTop": {
            "showBorder": aot.get("showBorder").and_then(Value::as_bool).unwrap_or(true),
            "borderColor": aot.get("borderColor").and_then(Value::as_str).unwrap_or("#0ea5e9"),
            "borderWidth": aot.get("borderThickness").or_else(|| aot.get("borderWidth")).and_then(Value::as_i64).unwrap_or(2)
        },
        "opacity": {
            "stepPercent": op.get("stepPercent").and_then(Value::as_i64).unwrap_or(10),
            "minPercent": op.get("minPercent").and_then(Value::as_i64).unwrap_or(25),
            "altWheelEnabled": op.get("wheelOnTitlebar").or_else(|| op.get("altWheelEnabled")).and_then(Value::as_bool).unwrap_or(true)
        },
        "altDrag": {
            "bringToFront": true,
            "modifier": ad.get("modifier").and_then(Value::as_str).unwrap_or("alt"),
            "snapToZones": ad.get("snapToZones").and_then(Value::as_bool).unwrap_or(true),
            "snapToEdges": ad.get("snapToEdges").and_then(Value::as_bool).unwrap_or(true),
            "excludedApps": alt_drag_excluded
        },
        "focusBorder": {
            "borderColor": fb.get("color").or_else(|| fb.get("borderColor")).and_then(Value::as_str).unwrap_or("#8b5cf6"),
            "borderWidth": fb.get("thickness").or_else(|| fb.get("borderWidth")).and_then(Value::as_i64).unwrap_or(2),
            "cornerRadius": fb.get("cornerRadius").and_then(Value::as_i64).unwrap_or(10),
            "opacity": fb.get("opacity").and_then(Value::as_f64).unwrap_or(0.92)
        },
        "multiMonitor": {
            "keepProportionalSize": true,
            "centerNewWindows": mm.get("centerNewWindows").and_then(Value::as_bool).unwrap_or(false),
            "enableTrayMinimize": mm.get("enableTrayMinimize").and_then(Value::as_bool).unwrap_or(true)
        },
        "workspaces": {
            "minimizeUnrelated": ws.get("minimizeUnrelated").and_then(Value::as_bool).unwrap_or(false),
            "unrelatedAction": ws.get("unrelatedAction").and_then(Value::as_str).unwrap_or("keep"),
            "items": ws.get("items").cloned().unwrap_or_else(|| json!([]))
        }
    })
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn ui_and_rust_layout_roundtrip_preserves_grid_and_canvas_geometry() {
        let ui_canvas = json!({
            "id": "custom_canvas_1",
            "name": "自由画布",
            "type": "canvas",
            "builtin": false,
            "gap": 12,
            "hotkeyDigit": 3,
            "zones": [
                { "id": 0, "x": 10.0, "y": 5.0, "w": 40.0, "h": 90.0 },
                { "id": 1, "x": 52.0, "y": 5.0, "w": 38.0, "h": 90.0 }
            ]
        });
        let rust_canvas = translate_ui_layout_to_rust(&ui_canvas);
        assert_eq!(rust_canvas["zones"][0]["width"].as_f64().unwrap(), 0.4);
        assert_eq!(rust_canvas["zones"][0]["height"].as_f64().unwrap(), 0.9);
        assert_eq!(rust_canvas["hotkeyDigit"].as_i64(), Some(3));

        let back = translate_rust_layout_to_ui(&rust_canvas);
        assert_eq!(back["zones"][0]["w"].as_f64().unwrap(), 40.0);
        assert_eq!(back["zones"][0]["h"].as_f64().unwrap(), 90.0);
        assert_eq!(back["hotkeyDigit"].as_i64(), Some(3));

        let ui_grid = json!({
            "id": "custom_grid_1",
            "name": "主次三栏",
            "type": "grid",
            "rows": 1,
            "columns": 3,
            "rowPercents": [100],
            "colPercents": [25, 50, 25],
            "cellMap": [[0, 1, 2]]
        });
        let rust_grid = translate_ui_layout_to_rust(&ui_grid);
        assert_eq!(rust_grid["colWeights"], json!([25.0, 50.0, 25.0]));
        assert_eq!(rust_grid["cellChildMap"], json!([[0, 1, 2]]));
        let back_grid = translate_rust_layout_to_ui(&rust_grid);
        assert_eq!(back_grid["colPercents"], json!([25.0, 50.0, 25.0]));
        assert_eq!(back_grid["cellMap"], json!([[0, 1, 2]]));
    }

    #[test]
    fn normalized_state_merges_legacy_and_settings_without_shadowing_updates() {
        let cfg = ConfigStore::new();
        let _ = cfg.set_value("/windowManager/enabled", json!(true));
        let _ = cfg.set_value("/windowManager/features/workspaces", json!(false));
        let _ = cfg.set_value("/windowManager/settings/features/workspaces", json!(true));
        let _ = cfg.set_value("/windowManager/settings/workspaces/items", json!([{ "id": "ws1", "name": "Dev", "apps": [] }]));

        let (en, st) = load_normalized_wm_state(&cfg);
        assert!(en);
        assert_eq!(st["features"]["workspaces"], json!(true));
        assert_eq!(st["workspaces"]["items"].as_array().unwrap().len(), 1);
        assert_eq!(st["snapZones"]["layouts"].as_array().unwrap().len(), 6);
    }
}
