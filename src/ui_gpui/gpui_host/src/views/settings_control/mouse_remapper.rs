// ─────────────────────────────────────────────────────────────────────────────
// settings_control/mouse_remapper.rs — 鼠标按键映射主工作台、数据模型、
//                                      双页签切换、F13–F24 快选与纯函数单测
//
// 职责：
//   1. 承接 GitHub Issue #202（鼠标按键映射 + 中键原生滚动指示器屏蔽）、#442（罗技/雷蛇
//      多键鼠 F13–F24 扩展与多鼠标设备过滤）与 #299（一键呼出应用专属超级面板）；
//   2. 与 mouse_remapper_editor.rs 物理分层：本文件负责强类型数据模型、纯函数逻辑、
//      顶栏总控卡、规则列表与单元测试；编辑器表单与实时录制器位于 mouse_remapper_editor.rs；
//   3. 严格复用 SettingsAppView 既有 ui_strings / ui_flags / ui_values / domains 通道，
//      零改动 settings_view.rs，全链路零 Emoji、Lucide 矢量图标、统一排版与 RTL 原语。
// ─────────────────────────────────────────────────────────────────────────────

use super::*;

/// 扩展功能键 F13–F24 常量表（供罗技 Options+ / G HUB / 雷蛇驱动额外按键承接）
pub(super) const F13_TO_F24_KEYS: &[&str] = &[
    "F13", "F14", "F15", "F16", "F17", "F18", "F19", "F20", "F21", "F22", "F23", "F24",
];

/// 一键呼出应用专属超级面板的标准内置目标值（对齐 BuiltinCommandBus::OpenSuperPanel = 52）
pub(super) const SUPERPANEL_BUILTIN_TARGET: &str = "OpenSuperPanel";
pub(super) const SUPERPANEL_BUILTIN_CMD_ID: i64 = 52;

/// 5 键 + 横倾滚轮规范目录：(id, 中文名, English) — ID 与 C++ MouseRemapMatcher::buttonToString 1:1 对齐
pub(super) const MOUSE_BUTTON_SPECS: &[(&str, &str, &str)] = &[
    ("middle", "中键", "Middle"),
    ("x1", "侧键 X1", "Side X1"),
    ("x2", "侧键 X2", "Side X2"),
    ("tilt_left", "滚轮左倾", "Tilt Left"),
    ("tilt_right", "滚轮右倾", "Tilt Right"),
];

/// 支持的修饰键规范顺序
pub(super) const MOUSE_MODIFIER_ORDER: &[&str] = &["Ctrl", "Alt", "Shift"];

/// 触发方式目录：(id, 中文名, English)
pub(super) const MOUSE_TRIGGER_MODES: &[(&str, &str, &str)] = &[
    ("click", "单击", "Click"),
    ("double_click", "双击", "Double Click"),
    ("long_press", "长按", "Long Press"),
];

/// 高频组合键快捷预设
pub(super) const MOUSE_QUICK_COMBOS: &[&str] = &[
    "Ctrl+W",
    "Ctrl+Shift+T",
    "Alt+Left",
    "Alt+Right",
    "Ctrl+C",
    "Ctrl+V",
    "Win+Tab",
    "Ctrl+Tab",
];

/// 本机鼠标设备条目（1:1 对齐 C++ `mouseRemapper.listDevices` 下发结构）
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MouseDeviceInfo {
    pub id: String,
    pub name: String,
    pub detail: String,
    pub is_active: bool,
}

/// 鼠标按键映射单条规则（1:1 对齐 C++ `MouseRemapMatcher::settingsToJson` 往返契约）
#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct MouseRemapRule {
    pub id: String,
    pub enabled: bool,
    pub label: String,
    pub button: String,
    pub trigger_mode: String,
    pub modifiers: Vec<String>,
    pub long_press_ms: i64,
    pub double_click_ms: i64,
    pub scope_mode: String,
    pub apps: Vec<String>,
    pub device_id: String,
    pub device_name: String,
    pub target_type: String,
    pub target_value: String,
    pub command_param: String,
}

/// 规范化鼠标触发按键 ID（1:1 对齐 C++ `MouseRemapMatcher::buttonToString`）
pub(super) fn normalize_mouse_button(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "x1" | "mousex1" | "xbutton1" | "mouse4" | "back" | "side1" | "xb1" => "x1",
        "x2" | "mousex2" | "xbutton2" | "mouse5" | "forward" | "side2" | "xb2" => "x2",
        "tilt_left" | "tiltleft" | "wheel_left" | "wheelleft" | "hwheel_left" => "tilt_left",
        "tilt_right" | "tiltright" | "wheel_right" | "wheelright" | "hwheel_right" => "tilt_right",
        _ => "middle",
    }
}

/// 判断按键是否为横向倾轮（横倾滚轮硬件无按住/松开双态，自动锁定为单击）
pub(super) fn is_wheel_tilt_button(button: &str) -> bool {
    matches!(normalize_mouse_button(button), "tilt_left" | "tilt_right")
}

/// 规范化触发方式（横倾滚轮强制锁定 `"click"`）
pub(super) fn normalize_mouse_trigger_mode(raw: &str, button: &str) -> &'static str {
    if is_wheel_tilt_button(button) {
        return "click";
    }
    match raw.trim().to_ascii_lowercase().as_str() {
        "double" | "double_click" | "doubleclick" | "dblclick" => "double_click",
        "long" | "long_press" | "longpress" | "hold" => "long_press",
        _ => "click",
    }
}

/// 规范化并按 Ctrl -> Alt -> Shift 顺序去重修饰键数组
pub(super) fn normalize_mouse_modifiers(raw_mods: &[String]) -> Vec<String> {
    let mut has_ctrl = false;
    let mut has_alt = false;
    let mut has_shift = false;
    for m in raw_mods {
        match m.trim().to_ascii_lowercase().as_str() {
            "ctrl" | "control" | "lctrl" | "rctrl" => has_ctrl = true,
            "alt" | "lalt" | "ralt" => has_alt = true,
            "shift" | "lshift" | "rshift" => has_shift = true,
            _ => {}
        }
    }
    let mut out = Vec::with_capacity(3);
    if has_ctrl {
        out.push("Ctrl".to_string());
    }
    if has_alt {
        out.push("Alt".to_string());
    }
    if has_shift {
        out.push("Shift".to_string());
    }
    out
}

/// 将 GPUI Modifiers 转为规范修饰键数组
pub(super) fn modifiers_from_gpui(mods: gpui_kit::Modifiers) -> Vec<String> {
    let mut out = Vec::with_capacity(3);
    if mods.control {
        out.push("Ctrl".to_string());
    }
    if mods.alt {
        out.push("Alt".to_string());
    }
    if mods.shift {
        out.push("Shift".to_string());
    }
    out
}

/// 将 GPUI 鼠标按下事件捕获为 `(button_id, modifiers)`；左/右键返回 Err 以防破坏正常点选
pub(super) fn capture_mouse_button_from_event(
    btn: MouseButton,
    mods: gpui_kit::Modifiers,
) -> Result<(&'static str, Vec<String>), ()> {
    let mapped = match btn {
        MouseButton::Middle => "middle",
        MouseButton::Navigate(gpui_kit::NavigationDirection::Back) => "x1",
        MouseButton::Navigate(gpui_kit::NavigationDirection::Forward) => "x2",
        _ => return Err(()),
    };
    Ok((mapped, modifiers_from_gpui(mods)))
}

/// 从水平滚动增量捕获横倾滚轮方向；垂直滚动返回 None
pub(super) fn capture_mouse_wheel_tilt(
    dx: f32,
    dy: f32,
    mods: gpui_kit::Modifiers,
) -> Option<(&'static str, Vec<String>)> {
    if !dx.is_finite() || !dy.is_finite() {
        return None;
    }
    if dx.abs() <= dy.abs() || dx.abs() < 0.01 {
        return None;
    }
    let btn = if dx > 0.0 {
        "tilt_right"
    } else {
        "tilt_left"
    };
    Some((btn, modifiers_from_gpui(mods)))
}

/// 规范化应用作用域模式（1:1 对齐 C++ `MouseRemapMatcher::appScopeModeToString`）
pub(super) fn normalize_mouse_scope_mode(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "whitelist" | "include" | "only" | "specific" => "whitelist",
        "blacklist" | "exclude" | "except" => "blacklist",
        _ => "all",
    }
}

/// 规范化目标动作类型
pub(super) fn normalize_mouse_target_type(raw: &str) -> &'static str {
    match raw.trim().to_ascii_lowercase().as_str() {
        "builtin" | "command" | "superpanel" => "builtin",
        "workflow" => "workflow",
        "combo" | "hotkey" | "key" | "shortcut" => "combo",
        "program" | "app" | "launch" => "program",
        "text" | "send_text" => "text",
        "disabled" | "none" | "swallow" => "disabled",
        _ => "builtin",
    }
}

/// 判断目标动作是否为「呼出应用专属超级面板」
pub(super) fn is_superpanel_target(target_type: &str, target_value: &str) -> bool {
    if normalize_mouse_target_type(target_type) != "builtin" {
        return false;
    }
    let v = target_value.trim();
    v.eq_ignore_ascii_case(SUPERPANEL_BUILTIN_TARGET)
        || v.eq_ignore_ascii_case("open_super_panel")
        || v == "52"
}

/// 鼠标触发键可读名称
pub(super) fn mouse_button_label(button: &str) -> String {
    let norm = normalize_mouse_button(button);
    for (id, zh, en) in MOUSE_BUTTON_SPECS {
        if *id == norm {
            return i18n::t_or_str("", zh, en);
        }
    }
    i18n::t_or_str("", "中键", "Middle")
}

/// 触发方式可读名称
pub(super) fn mouse_trigger_mode_label(mode: &str) -> String {
    let norm = match mode.trim().to_ascii_lowercase().as_str() {
        "double_click" | "double" => "double_click",
        "long_press" | "long" => "long_press",
        _ => "click",
    };
    for (id, zh, en) in MOUSE_TRIGGER_MODES {
        if *id == norm {
            return i18n::t_or_str("", zh, en);
        }
    }
    i18n::t_or_str("", "单击", "Click")
}

/// 格式化完整鼠标触发描述（如 `Alt + 侧键 X1 · 长按` / `中键 · 单击`）
pub(super) fn format_mouse_trigger_summary(
    button: &str,
    modifiers: &[String],
    trigger_mode: &str,
) -> String {
    let norm_btn = normalize_mouse_button(button);
    let norm_mods = normalize_mouse_modifiers(modifiers);
    let norm_mode = normalize_mouse_trigger_mode(trigger_mode, norm_btn);
    let btn_lbl = mouse_button_label(norm_btn);
    let mode_lbl = mouse_trigger_mode_label(norm_mode);
    if norm_mods.is_empty() {
        format!("{btn_lbl} · {mode_lbl}")
    } else {
        format!("{} + {btn_lbl} · {mode_lbl}", norm_mods.join(" + "))
    }
}

/// 目标动作类型微徽章名称
pub(super) fn mouse_target_type_label(target_type: &str, target_value: &str) -> String {
    if is_superpanel_target(target_type, target_value) {
        return i18n::t_or_str("", "超级面板", "Super Panel");
    }
    match normalize_mouse_target_type(target_type) {
        "builtin" => i18n::tr_zh_str("内置命令"),
        "workflow" => i18n::tr_zh_str("动作流"),
        "combo" => i18n::t_or_str("", "快捷键", "Shortcut"),
        "program" => i18n::tr_zh_str("启动程序"),
        "text" => i18n::tr_zh_str("输入文本"),
        "disabled" => i18n::t_or_str("", "屏蔽按键", "Block Button"),
        _ => i18n::tr_zh_str("内置命令"),
    }
}

/// 目标动作可读摘要
pub(super) fn format_mouse_target_summary(
    rule: &MouseRemapRule,
    workflows_catalog: &[Value],
    domains: &std::collections::HashMap<String, Value>,
) -> String {
    if is_superpanel_target(&rule.target_type, &rule.target_value) {
        return i18n::t_or_str("", "呼出应用专属超级面板", "Open App-Specific Super Panel");
    }
    match normalize_mouse_target_type(&rule.target_type) {
        "disabled" => {
            i18n::t_or_str("", "屏蔽原按键（吞掉事件）", "Block Original Button (Swallow)")
        }
        "builtin" => {
            if let Ok(idx) = rule.target_value.trim().parse::<i64>() {
                let lbl = builtin_command_label(idx);
                let resolved = resolve_builtin_param_display(domains, idx, &rule.command_param);
                if resolved.is_empty() {
                    lbl
                } else {
                    format!("{lbl} ({resolved})")
                }
            } else if rule.target_value.trim().is_empty() {
                i18n::t_or_str("", "未选择内置命令", "No Built-in Command")
            } else {
                rule.target_value.clone()
            }
        }
        "workflow" => {
            let wf_id = rule.target_value.trim();
            if wf_id.is_empty() {
                return i18n::tr_zh_str("未选择动作流");
            }
            if let Some(found) = workflows_catalog
                .iter()
                .find(|w| w.get("id").and_then(Value::as_str) == Some(wf_id))
            {
                if let Some(name) = found
                    .get("name")
                    .and_then(Value::as_str)
                    .map(str::trim)
                    .filter(|s| !s.is_empty())
                {
                    return name.to_string();
                }
            }
            if let Some((_, zh, en)) = super::builtin_commands::FALLBACK_WORKFLOW_PRESETS
                .iter()
                .find(|(id, _, _)| *id == wf_id)
            {
                return i18n::t_or_str("", zh, en);
            }
            wf_id.to_string()
        }
        "text" => {
            let short: String = rule
                .target_value
                .replace(['\r', '\n'], " ")
                .chars()
                .take(40)
                .collect();
            format!("\"{short}\"")
        }
        _ => rule.target_value.clone(),
    }
}

impl MouseRemapRule {
    /// 从后端或持久化 JSON 对象宽容解析规则
    pub(super) fn from_json(v: &Value) -> Option<Self> {
        let obj = v.as_object()?;
        let button = normalize_mouse_button(
            obj.get("button")
                .or_else(|| obj.get("triggerButton"))
                .and_then(Value::as_str)
                .unwrap_or("middle"),
        )
        .to_string();
        let trigger_mode = normalize_mouse_trigger_mode(
            obj.get("triggerMode")
                .or_else(|| obj.get("trigger"))
                .or_else(|| obj.get("gesture"))
                .and_then(Value::as_str)
                .unwrap_or("click"),
            &button,
        )
        .to_string();
        let raw_mods: Vec<String> = obj
            .get("modifiers")
            .and_then(Value::as_array)
            .map(|a| a.iter().filter_map(Value::as_str).map(String::from).collect())
            .unwrap_or_default();
        let modifiers = normalize_mouse_modifiers(&raw_mods);
        let scope_mode = normalize_mouse_scope_mode(
            obj.get("appScopeMode")
                .or_else(|| obj.get("scopeMode"))
                .or_else(|| obj.get("appScope"))
                .and_then(Value::as_str)
                .unwrap_or("all"),
        )
        .to_string();
        let long_press_ms = obj
            .get("longPressMs")
            .and_then(Value::as_i64)
            .unwrap_or(380)
            .clamp(180, 1500);
        let double_click_ms = obj
            .get("doubleClickMs")
            .and_then(Value::as_i64)
            .unwrap_or(280)
            .clamp(150, 600);
        let apps: Vec<String> = if let Some(arr) = obj
            .get("apps")
            .or_else(|| obj.get("targetApps"))
            .and_then(Value::as_array)
        {
            let joined: Vec<&str> = arr.iter().filter_map(Value::as_str).collect();
            parse_multi_process_names(&joined.join(","))
        } else if let Some(s) = obj
            .get("apps")
            .or_else(|| obj.get("targetApps"))
            .and_then(Value::as_str)
        {
            parse_multi_process_names(s)
        } else {
            Vec::new()
        };
        let device_id = obj
            .get("deviceFilter")
            .or_else(|| obj.get("deviceId"))
            .or_else(|| obj.get("device"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let device_name = obj
            .get("deviceName")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let target_type = normalize_mouse_target_type(
            obj.get("targetType")
                .and_then(Value::as_str)
                .unwrap_or("builtin"),
        )
        .to_string();
        let target_value = obj
            .get("targetValue")
            .and_then(|tv| {
                tv.as_str()
                    .map(String::from)
                    .or_else(|| tv.as_i64().map(|n| n.to_string()))
            })
            .or_else(|| {
                obj.get("workflowId")
                    .and_then(Value::as_str)
                    .map(String::from)
            })
            .unwrap_or_default();
        let command_param = obj
            .get("commandParam")
            .or_else(|| obj.get("builtinParam"))
            .and_then(Value::as_str)
            .unwrap_or("")
            .trim()
            .to_string();
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();
        let enabled = obj.get("enabled").and_then(Value::as_bool).unwrap_or(true);
        let label = obj
            .get("name")
            .or_else(|| obj.get("label"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("")
            .to_string();

        Some(Self {
            id,
            enabled,
            label,
            button,
            trigger_mode,
            modifiers,
            long_press_ms,
            double_click_ms,
            scope_mode,
            apps,
            device_id,
            device_name,
            target_type,
            target_value,
            command_param,
        })
    }

    /// 序列化为标准后端持久化 JSON（1:1 严格对齐 C++ `MouseRemapMatcher::settingsFromJson`）
    pub(super) fn to_json(&self) -> Value {
        let norm_btn = normalize_mouse_button(&self.button);
        let norm_mode = normalize_mouse_trigger_mode(&self.trigger_mode, norm_btn);
        let norm_mods: Vec<String> = normalize_mouse_modifiers(&self.modifiers)
            .into_iter()
            .map(|m| m.to_ascii_lowercase())
            .collect();
        let norm_scope = normalize_mouse_scope_mode(&self.scope_mode);
        let norm_type = normalize_mouse_target_type(&self.target_type);
        let norm_apps = if norm_scope == "all" {
            Vec::new()
        } else {
            parse_multi_process_names(&self.apps.join(","))
        };
        let mut obj = json!({
            "id": self.id,
            "name": self.label,
            "enabled": self.enabled,
            "button": norm_btn,
            "modifiers": norm_mods,
            "triggerMode": norm_mode,
            "longPressMs": self.long_press_ms.clamp(180, 1500),
            "doubleClickMs": self.double_click_ms.clamp(150, 600),
            "appScopeMode": norm_scope,
            "apps": norm_apps,
            "deviceFilter": self.device_id.trim(),
            "targetType": norm_type,
            "targetValue": self.target_value,
        });
        if !self.command_param.trim().is_empty() {
            if let Some(map) = obj.as_object_mut() {
                map.insert("commandParam".into(), json!(self.command_param.trim()));
            }
        }
        obj
    }
}

/// 解析本机鼠标设备列表（1:1 对齐 C++ `mouseRemapper.listDevices` 下发结构）
pub(super) fn parse_mouse_devices(val: Option<&Value>) -> Vec<MouseDeviceInfo> {
    let Some(v) = val else {
        return Vec::new();
    };
    let arr_opt = v
        .as_array()
        .or_else(|| v.get("devices").and_then(Value::as_array))
        .or_else(|| v.get("items").and_then(Value::as_array));
    let Some(arr) = arr_opt else {
        return Vec::new();
    };
    let mut out = Vec::new();
    for item in arr {
        let Some(id) = item
            .get("deviceId")
            .or_else(|| item.get("id"))
            .or_else(|| item.get("devicePath"))
            .or_else(|| item.get("rawPath"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
        else {
            continue;
        };
        let name = item
            .get("displayName")
            .or_else(|| item.get("name"))
            .or_else(|| item.get("friendlyName"))
            .or_else(|| item.get("productName"))
            .or_else(|| item.get("label"))
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .unwrap_or(id)
            .to_string();
        let vendor = item
            .get("vendorName")
            .or_else(|| item.get("vendor"))
            .or_else(|| item.get("manufacturer"))
            .and_then(Value::as_str)
            .map(str::trim)
            .unwrap_or("");
        let buttons = item.get("buttonCount").and_then(Value::as_u64).unwrap_or(0);
        let is_active = item
            .get("isActive")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let detail = if !vendor.is_empty() && !name.to_ascii_lowercase().contains(&vendor.to_ascii_lowercase()) {
            if buttons > 0 {
                format!("{vendor} · {buttons}B")
            } else {
                vendor.to_string()
            }
        } else if buttons > 0 {
            format!("{buttons}B")
        } else {
            String::new()
        };
        if !out.iter().any(|d: &MouseDeviceInfo| d.id == id) {
            out.push(MouseDeviceInfo {
                id: id.to_string(),
                name,
                detail,
                is_active,
            });
        }
    }
    out
}

/// 解析 `_mouse_remapper` 域配置
pub(super) fn parse_mouse_remapper_state(val: Option<&Value>) -> (bool, bool, Vec<MouseRemapRule>) {
    let Some(v) = val else {
        return (false, false, Vec::new());
    };
    let enabled = v.get("enabled").and_then(Value::as_bool).unwrap_or(false);
    let suppress_mid = v
        .get("suppressMiddleAutoScroll")
        .and_then(Value::as_bool)
        .unwrap_or(false);
    let rules: Vec<MouseRemapRule> = v
        .get("rules")
        .or_else(|| v.get("mappings"))
        .and_then(Value::as_array)
        .map(|arr| arr.iter().filter_map(MouseRemapRule::from_json).collect())
        .unwrap_or_default();
    (enabled, suppress_mid, rules)
}

/// 检测同触发组合、同设备与同作用域的重复规则
pub(super) fn find_duplicate_mouse_rule_index(
    rules: &[MouseRemapRule],
    candidate: &MouseRemapRule,
    exclude_idx: Option<usize>,
) -> Option<usize> {
    let cand_btn = normalize_mouse_button(&candidate.button);
    let cand_mode = normalize_mouse_trigger_mode(&candidate.trigger_mode, cand_btn);
    let cand_mods = normalize_mouse_modifiers(&candidate.modifiers);
    let cand_scope = normalize_mouse_scope_mode(&candidate.scope_mode);
    let cand_apps = parse_multi_process_names(&candidate.apps.join(","));
    let cand_dev = candidate.device_id.trim();

    rules.iter().enumerate().find_map(|(idx, r)| {
        if exclude_idx == Some(idx) {
            return None;
        }
        let r_btn = normalize_mouse_button(&r.button);
        let r_mode = normalize_mouse_trigger_mode(&r.trigger_mode, r_btn);
        if r_btn != cand_btn || r_mode != cand_mode {
            return None;
        }
        if normalize_mouse_modifiers(&r.modifiers) != cand_mods {
            return None;
        }
        if r.device_id.trim() != cand_dev {
            return None;
        }
        let r_scope = normalize_mouse_scope_mode(&r.scope_mode);
        if r_scope != cand_scope {
            return None;
        }
        if r_scope == "all" {
            return Some(idx);
        }
        let r_apps = parse_multi_process_names(&r.apps.join(","));
        if r_apps == cand_apps {
            Some(idx)
        } else {
            None
        }
    })
}

/// 编解码草稿修饰键集合（使用 ui_strings 持久化，零改动 SettingsAppView 字段）
pub(super) fn decode_draft_modifiers(raw: &str) -> Vec<String> {
    let parts: Vec<String> = raw
        .split(',')
        .map(str::trim)
        .filter(|s| !s.is_empty())
        .map(String::from)
        .collect();
    normalize_mouse_modifiers(&parts)
}

pub(super) fn encode_draft_modifiers(mods: &[String]) -> String {
    normalize_mouse_modifiers(mods).join(",")
}

/// 将规则目标类型映射为表单 7 态选择器 ID（把 `builtin:OpenSuperPanel` 提升为独立一键项）
pub(super) fn rule_to_ui_target_kind(rule: &MouseRemapRule) -> &'static str {
    if is_superpanel_target(&rule.target_type, &rule.target_value) {
        return "superpanel";
    }
    match normalize_mouse_target_type(&rule.target_type) {
        "builtin" => "builtin",
        "workflow" => "workflow",
        "combo" => "combo",
        "program" => "program",
        "text" => "text",
        "disabled" => "disabled",
        _ => "superpanel",
    }
}

impl SettingsAppView {
    /// 读取当前双页签子页签（`"keyboard"` 或 `"mouse"`）
    pub(super) fn active_remapper_subtab(&self) -> &'static str {
        match self.ui_strings.get("kbd_remap_subtab").map(String::as_str) {
            Some("mouse") => "mouse",
            _ => "keyboard",
        }
    }

    /// 渲染「键盘映射 | 鼠标按键映射」顶部优雅双页签分段工作台切换条
    pub(super) fn render_kbd_mouse_subtab_switcher(
        &mut self,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let cur = self.active_remapper_subtab();
        let (_, _, mouse_rules) = parse_mouse_remapper_state(self.domains.get("_mouse_remapper"));
        let mouse_lbl = if mouse_rules.is_empty() {
            i18n::t_or_str("", "鼠标按键映射", "Mouse Remapper")
        } else {
            let cnt = mouse_rules.len().to_string();
            fmt_bilingual(
                "鼠标按键映射 ({{count}})",
                "Mouse Remapper ({{count}})",
                &[("count", cnt.as_str())],
            )
        };
        let kbd_lbl = i18n::tr_zh_str("键盘映射");

        h_dir()
            .w_full()
            .min_w_0()
            .items_center()
            .justify_between()
            .flex_wrap()
            .gap(px(8.0))
            .child(
                segmented_track(pal)
                    .child(
                        segmented_item(
                            "rm-subtab-keyboard",
                            kbd_lbl,
                            cur == "keyboard",
                            28.0,
                            pal,
                        )
                        .on_click(cx.listener(|this, _, _, cx| {
                            this.ui_strings
                                .insert("kbd_remap_subtab".into(), "keyboard".into());
                            cx.notify();
                        })),
                    )
                    .child(
                        segmented_item("rm-subtab-mouse", mouse_lbl, cur == "mouse", 28.0, pal)
                            .on_click(cx.listener(|this, _, _, cx| {
                                this.ui_strings
                                    .insert("kbd_remap_subtab".into(), "mouse".into());
                                this.ensure_mouse_remapper_loaded(false, cx);
                                cx.notify();
                            })),
                    ),
            )
            .child(
                h_dir()
                    .gap(px(6.0))
                    .items_center()
                    .child(
                        lucide_svg(if cur == "mouse" { "mouse" } else { "keyboard" }, 13.5)
                            .text_color(pal.text_muted),
                    )
                    .child(
                        div()
                            .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                            .font_weight(FontWeight::MEDIUM)
                            .text_color(pal.text_muted)
                            .child(if cur == "mouse" {
                                i18n::t_or(
                                    "",
                                    "中键 / 侧键 / 倾轮映射 · 中键防误滚动 · 多鼠标分应用",
                                    "Middle / Side / Tilt remapping · Middle scroll block · Per-app & device",
                                )
                            } else {
                                i18n::t_or(
                                    "",
                                    "支持单键、组合键、CapsLock 层与罗技/雷蛇 F13–F24 扩展键",
                                    "Single keys, combos, CapsLock layer & F13–F24 for multi-button mice",
                                )
                            }),
                    ),
            )
    }

    /// 渲染可展开的 `F13–F24` 罗技/雷蛇多键鼠标扩展功能键快选条（供键盘映射触发键与目标键复用）
    pub(super) fn render_f13_f24_quick_bar(
        &mut self,
        id_prefix: &'static str,
        flag_key: &'static str,
        target_slot: super::LazyInputSlot,
        pal: GpuiPalette,
        cx: &mut Context<Self>,
    ) -> Div {
        let is_open = self.ui_flags.get(flag_key).copied().unwrap_or(false);
        let cur_val = self.lazy_input(target_slot).read(cx).value().trim().to_string();

        v_flex()
            .w_full()
            .min_w_0()
            .p(px(9.0))
            .rounded(px(R_CONTROL))
            .bg(pal.surface_bg)
            .border_1()
            .border_color(if is_open { pal.accent_border } else { pal.border_hairline })
            .gap(px(7.0))
            .child(
                h_dir()
                    .w_full()
                    .min_w_0()
                    .items_center()
                    .justify_between()
                    .flex_wrap()
                    .gap(px(6.0))
                    .child(
                        h_dir()
                            .flex_1()
                            .min_w_0()
                            .gap(px(6.0))
                            .items_center()
                            .child(
                                lucide_svg("mouse", 13.5)
                                    .flex_shrink_0()
                                    .text_color(pal.accent_text),
                            )
                            .child(
                                div()
                                    .min_w_0()
                                    .text_start_dir()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::t_or(
                                        "",
                                        "F13–F24 扩展功能键（承接罗技 Options+ / G HUB 多键鼠标）",
                                        "F13–F24 Extended Keys (Logi Options+ / G HUB Extra Mouse Buttons)",
                                    )),
                            ),
                    )
                    .child(
                        std_button(
                            SharedString::from(format!("{id_prefix}-f13-toggle")),
                            if is_open {
                                i18n::t_or_str("", "收起 F13–F24", "Hide F13–F24")
                            } else {
                                i18n::t_or_str("", "展开快选 F13–F24", "Quick Pick F13–F24")
                            },
                            BTN_H_COMPACT,
                        )
                        .flex_shrink_0()
                        .ghost()
                        .icon(t3k_btn_icon(if is_open { "chevron-up" } else { "chevron-down" }))
                        .on_click(cx.listener(move |this, _, _, cx| {
                            let next = !this.ui_flags.get(flag_key).copied().unwrap_or(false);
                            this.ui_flags.insert(flag_key.to_string(), next);
                            cx.notify();
                        })),
                    ),
            )
            .when(is_open, |col| {
                col.child(
                    div()
                        .w_full()
                        .text_start_dir()
                        .text_size(crate::typography::fpx(crate::typography::TYPE_CAPTION))
                        .font_weight(FontWeight::MEDIUM)
                        .text_color(pal.text_muted)
                        .child(i18n::t_or(
                            "",
                            "在罗技 Logi Options+、G HUB 或雷蛇 Synapse 中将多余侧键/拇指键映射为 F13–F24 后，可直接点击下方键帽或按该鼠键录入，再为不同应用绑定超级面板、动作流或快捷键。",
                            "Map extra buttons on Logitech / Razer mice to F13–F24 in Logi Options+ / G HUB / Synapse, then pick a key below or press the button to bind per-app actions.",
                        )),
                )
                .child(
                    h_dir()
                        .w_full()
                        .min_w_0()
                        .gap(px(5.5))
                        .flex_wrap()
                        .children(F13_TO_F24_KEYS.iter().enumerate().map(|(ki, k)| {
                            let k_str = *k;
                            let active = cur_val.eq_ignore_ascii_case(k_str);
                            clickable_kbd_preset_pill(
                                SharedString::from(format!("{id_prefix}-f13-{ki}")),
                                k_str,
                                true,
                                pal,
                            )
                            .when(active, |el| el.bg(pal.accent_soft).border_color(pal.accent))
                            .on_click(cx.listener(move |this, _, window, cx| {
                                this.lazy_input(target_slot)
                                    .update(cx, |s, cx| s.set_value(k_str, window, cx));
                                cx.notify();
                            }))
                        })),
                )
            })
    }

    /// 懒拉鼠标按键映射配置、本机鼠标设备列表及关联目录
    fn ensure_mouse_remapper_loaded(&mut self, force: bool, cx: &mut Context<Self>) {
        if !is_ipc_connected() {
            return;
        }
        let already = self.ui_flags.get("mr_fetched_once").copied().unwrap_or(false);
        if force || !already {
            self.ui_flags.insert("mr_fetched_once".into(), true);
            self.fetch_rpc_into("_mouse_remapper", "mouseRemapper.getSettings", json!({}), cx);
            self.fetch_rpc_into("_mouse_devices", "mouseRemapper.listDevices", json!({}), cx);
            if self.open_windows.is_empty() {
                self.fetch_rpc_into("_open_windows", "window.getOpenWindows", json!({}), cx);
            }
            if self.workflows_catalog.is_empty() {
                self.fetch_rpc_into("_workflows", "workflow.getAll", json!({}), cx);
            }
        }
    }

    /// 提交鼠标映射配置补丁（乐观更新内存态 + IPC 提交 + 自动回拉刷新 `_mouse_remapper`）
    pub(super) fn commit_mouse_remapper_patch(
        &mut self,
        patch: Value,
        optimistic_next: Value,
        success_msg: String,
        cx: &mut Context<Self>,
    ) {
        self.domains
            .insert("_mouse_remapper".to_string(), optimistic_next);
        if !is_ipc_connected() {
            self.toast_text = Some((success_msg, false));
            cx.notify();
            return;
        }
        let q_toast = self.pending_toasts.clone();
        let q_dom = self.pending_domain_updates.clone();
        let dirty = self.async_dirty.clone();
        call_rpc("settings", "mouseRemapper.updateSettings", patch, move |val| {
            let ok = val
                .get("success")
                .or_else(|| val.get("ok"))
                .and_then(Value::as_bool)
                .unwrap_or(true);
            let err_raw = val
                .get("error")
                .or_else(|| val.get("errorCode"))
                .or_else(|| val.get("errorMessage"))
                .and_then(Value::as_str)
                .unwrap_or("");
            let msg = if !ok || !err_raw.is_empty() {
                (friendly_backend_error(err_raw), true)
            } else {
                (success_msg, false)
            };
            if let Ok(mut g) = q_toast.lock() {
                g.push(msg);
            }
            let q_dom_refresh = q_dom.clone();
            let dirty_refresh = dirty.clone();
            call_rpc("settings", "mouseRemapper.getSettings", json!({}), move |fresh| {
                if fresh.is_object() {
                    if let Ok(mut g) = q_dom_refresh.lock() {
                        g.push(("_mouse_remapper".to_string(), fresh));
                    }
                    dirty_refresh.store(true, Ordering::Release);
                }
            });
            dirty.store(true, Ordering::Release);
        });
        cx.notify();
    }

    /// 渲染完整「鼠标按键映射」工作台（顶栏总控卡 + 规则编辑器 + 规则列表）
    pub(super) fn render_mouse_remapper_workbench(
        &mut self,
        pal: GpuiPalette,
        is_narrow: bool,
        window: &mut Window,
        cx: &mut Context<Self>,
    ) -> AnyElement {
        self.ensure_mouse_remapper_loaded(false, cx);

        // 消费鼠标映射「快捷键组合」内联录键回包（零改动 async_queue.rs / settings_view.rs）
        if let Some(combo) = self.ui_strings.remove("recorded_hk:mr-combo") {
            let c_inp = self.get_or_create_input(
                "mr-target-combo",
                &i18n::t_or_str(
                    "",
                    "输入或录制快捷键组合（如 Ctrl+W / Alt+Left）",
                    "Shortcut combo (e.g. Ctrl+W / Alt+Left)",
                ),
                window,
                cx,
            );
            c_inp.update(cx, |s, cx| s.set_value(combo, window, cx));
        }

        let (mr_enabled, suppress_mid_scroll, rules) =
            parse_mouse_remapper_state(self.domains.get("_mouse_remapper"));
        let devices = parse_mouse_devices(self.domains.get("_mouse_devices"));
        let form_open = self.ui_flags.get("mr_form_open").copied().unwrap_or(false);

        let editor_el = if form_open {
            Some(self.render_mouse_rule_editor_form(
                suppress_mid_scroll,
                &rules,
                &devices,
                pal,
                is_narrow,
                window,
                cx,
            ))
        } else {
            None
        };

        let rules_json_for_toggle: Vec<Value> = rules.iter().map(MouseRemapRule::to_json).collect();
        let rules_json_for_scroll = rules_json_for_toggle.clone();
        let domains_for_list = self.domains.clone();
        let workflows_for_list = self.workflows_catalog.clone();
        let rules_count_s = rules.len().to_string();

        v_flex()
            .w_full()
            .min_w_0()
            .gap(px(14.0))
            // 卡片 1：顶栏总控卡（引擎开关 + 中键滚动指示器屏蔽 + 罗技/雷蛇 6+ 键引导）
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(10.0))
                                    .items_center()
                                    .child(
                                        div()
                                            .size(px(34.0))
                                            .flex_shrink_0()
                                            .rounded(px(9.0))
                                            .bg(pal.accent_soft)
                                            .border_1()
                                            .border_color(pal.accent_border)
                                            .flex()
                                            .items_center()
                                            .justify_center()
                                            .child(
                                                lucide_svg("mouse", 17.0)
                                                    .text_color(pal.accent_text),
                                            ),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .items_start_dir()
                                            .gap(px(2.0))
                                            .child(
                                                h_dir()
                                                    .gap(px(7.0))
                                                    .items_center()
                                                    .flex_wrap()
                                                    .child(
                                                        div()
                                                            .text_size(crate::typography::fpx(
                                                                crate::typography::TYPE_SUBHEAD,
                                                            ))
                                                            .font_weight(FontWeight::SEMIBOLD)
                                                            .text_color(pal.text_primary)
                                                            .child(i18n::t_or(
                                                                "",
                                                                "鼠标按键映射",
                                                                "Mouse Button Remapper",
                                                            )),
                                                    )
                                                    .child(micro_tag(
                                                        if mr_enabled {
                                                            i18n::tr_zh_str("已开启")
                                                        } else {
                                                            i18n::tr_zh_str("已关闭")
                                                        },
                                                        mr_enabled,
                                                        pal,
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .text_start_dir()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::t_or(
                                                        "",
                                                        "将鼠标中键、侧键 X1/X2 与横向倾轮映射为超级面板、动作流、内置命令或快捷键，支持单击/双击/长按、分应用与多鼠标识别",
                                                        "Remap Middle, Side X1/X2, and horizontal tilt to Super Panel, workflows, built-in commands, or shortcuts with click/double/long press, per-app and per-device filters",
                                                    )),
                                            ),
                                    ),
                            )
                            .child(
                                Switch::new("mr-master-enabled")
                                    .checked(mr_enabled)
                                    .on_change(cx.listener(move |this, next_en, _, cx| {
                                        let next_state = json!({
                                            "enabled": *next_en,
                                            "suppressMiddleAutoScroll": suppress_mid_scroll,
                                            "rules": rules_json_for_toggle,
                                        });
                                        this.commit_mouse_remapper_patch(
                                            json!({ "enabled": *next_en }),
                                            next_state,
                                            if *next_en {
                                                i18n::t_or_str(
                                                    "",
                                                    "已开启鼠标按键映射引擎",
                                                    "Enabled Mouse Button Remapper",
                                                )
                                            } else {
                                                i18n::t_or_str(
                                                    "",
                                                    "已暂停鼠标按键映射引擎",
                                                    "Paused Mouse Button Remapper",
                                                )
                                            },
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(flat_divider(pal))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(2.0))
                                    .child(
                                        h_dir()
                                            .gap(px(6.0))
                                            .items_center()
                                            .child(
                                                lucide_svg("shield-check", 14.0)
                                                    .flex_shrink_0()
                                                    .text_color(pal.accent_text),
                                            )
                                            .child(
                                                div()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_BODY,
                                                    ))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or(
                                                        "",
                                                        "屏蔽鼠标中键默认滚动指示器",
                                                        "Suppress Middle-Click Auto-Scroll Indicator",
                                                    )),
                                            ),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or(
                                                "",
                                                "解决浏览器、PDF 与文档按中键时弹出上下滚动图标的问题，触发中键自定义动作更干脆（#202）",
                                                "Prevents browsers and PDF viewers from showing the auto-scroll icon on middle-click (#202)",
                                            )),
                                    ),
                            )
                            .child(
                                Switch::new("mr-suppress-mid-autoscroll")
                                    .checked(suppress_mid_scroll)
                                    .on_change(cx.listener(move |this, next_sup, _, cx| {
                                        let next_state = json!({
                                            "enabled": mr_enabled,
                                            "suppressMiddleAutoScroll": *next_sup,
                                            "rules": rules_json_for_scroll,
                                        });
                                        this.commit_mouse_remapper_patch(
                                            json!({ "suppressMiddleAutoScroll": *next_sup }),
                                            next_state,
                                            if *next_sup {
                                                i18n::t_or_str(
                                                    "",
                                                    "已开启屏蔽鼠标中键默认滚动指示器",
                                                    "Enabled middle-click auto-scroll suppression",
                                                )
                                            } else {
                                                i18n::t_or_str(
                                                    "",
                                                    "已恢复系统默认中键滚动行为",
                                                    "Restored default middle-click scroll behavior",
                                                )
                                            },
                                            cx,
                                        );
                                    })),
                            ),
                    )
                    .child(flat_divider(pal))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .px(px(12.0))
                            .py(px(10.0))
                            .rounded(px(R_CONTROL))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(10.0))
                            .child(
                                h_dir()
                                    .flex_1()
                                    .min_w_0()
                                    .gap(px(9.0))
                                    .items_center()
                                    .child(
                                        lucide_svg("sparkles", 15.0)
                                            .flex_shrink_0()
                                            .text_color(pal.accent_text),
                                    )
                                    .child(
                                        v_flex()
                                            .flex_1()
                                            .min_w_0()
                                            .items_start_dir()
                                            .gap(px(2.0))
                                            .child(
                                                div()
                                                    .text_start_dir()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_BODY,
                                                    ))
                                                    .font_weight(FontWeight::SEMIBOLD)
                                                    .text_color(pal.text_primary)
                                                    .child(i18n::t_or(
                                                        "",
                                                        "罗技 / 雷蛇 6+ 键鼠标扩展方案",
                                                        "Logitech / Razer 6+ Button Mouse Extension Guide",
                                                    )),
                                            )
                                            .child(
                                                div()
                                                    .w_full()
                                                    .text_start_dir()
                                                    .text_size(crate::typography::fpx(
                                                        crate::typography::TYPE_CAPTION,
                                                    ))
                                                    .font_weight(FontWeight::MEDIUM)
                                                    .text_color(pal.text_muted)
                                                    .child(i18n::t_or(
                                                        "",
                                                        "在 Logi Options+ / G HUB 将额外侧键或拇指键设为 F13–F24，即可在「键盘映射」中按应用自由绑定任意功能。",
                                                        "Assign extra thumb/side buttons to F13–F24 in Logi Options+ / G HUB, then bind any per-app action in Keyboard Remapper.",
                                                    )),
                                            ),
                                    ),
                            )
                            .child(
                                std_button(
                                    "mr-jump-kbd-f13",
                                    i18n::t_or_str(
                                        "",
                                        "去键盘映射绑定 F13–F24",
                                        "Bind F13–F24 in Keyboard",
                                    ),
                                    BTN_H_COMPACT,
                                )
                                .flex_shrink_0()
                                .outline()
                                .icon(t3k_btn_icon("keyboard-remap"))
                                .on_click(cx.listener(|this, _, _, cx| {
                                    this.ui_strings
                                        .insert("kbd_remap_subtab".into(), "keyboard".into());
                                    this.control_pages.rm_active_tab = "key";
                                    this.control_pages.rm_new_rule_open = true;
                                    this.ui_flags.insert("rm_f13_from_open".into(), true);
                                    cx.notify();
                                })),
                            ),
                    ),
            )
            // 卡片 2：规则管理与列表
            .child(
                elevated_card(pal)
                    .p(px(16.0))
                    .gap(px(12.0))
                    .child(
                        h_dir()
                            .w_full()
                            .min_w_0()
                            .items_center()
                            .justify_between()
                            .flex_wrap()
                            .gap(px(8.0))
                            .child(
                                v_flex()
                                    .flex_1()
                                    .min_w_0()
                                    .items_start_dir()
                                    .gap(px(2.0))
                                    .child(
                                        div()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_SUBHEAD,
                                            ))
                                            .font_weight(FontWeight::SEMIBOLD)
                                            .text_color(pal.text_primary)
                                            .child(fmt_bilingual(
                                                "鼠标映射规则 ({{count}})",
                                                "Mouse Mapping Rules ({{count}})",
                                                &[("count", rules_count_s.as_str())],
                                            )),
                                    )
                                    .child(
                                        div()
                                            .w_full()
                                            .text_start_dir()
                                            .text_size(crate::typography::fpx(
                                                crate::typography::TYPE_CAPTION,
                                            ))
                                            .font_weight(FontWeight::MEDIUM)
                                            .text_color(pal.text_muted)
                                            .child(i18n::t_or(
                                                "",
                                                "规则按应用与鼠标设备精准匹配；开启后即可即时响应中键、侧键与横倾滚轮",
                                                "Rules match per app and mouse device; changes take effect immediately once enabled",
                                            )),
                                    ),
                            )
                            .child(
                                std_button(
                                    "mr-toggle-form",
                                    if form_open {
                                        i18n::tr_zh_str("收起表单")
                                    } else {
                                        i18n::t_or_str("", "新增鼠标映射", "New Mouse Rule")
                                    },
                                    BTN_H_COMPACT,
                                )
                                .flex_shrink_0()
                                .when(!form_open, |b| b.primary())
                                .when(form_open, |b| b.outline())
                                .icon(t3k_btn_icon(if form_open { "x" } else { "plus" }))
                                .on_click(cx.listener(|this, _, window, cx| {
                                    let next =
                                        !this.ui_flags.get("mr_form_open").copied().unwrap_or(false);
                                    this.ui_flags.insert("mr_form_open".into(), next);
                                    if next {
                                        this.reset_mouse_rule_draft(window, cx);
                                    }
                                    cx.notify();
                                })),
                            ),
                    )
                    .when_some(editor_el, |col, form| {
                        col.child(flat_divider(pal)).child(form)
                    })
                    .child(if rules.is_empty() {
                        v_flex()
                            .w_full()
                            .min_w_0()
                            .py(px(26.0))
                            .px(px(20.0))
                            .rounded(px(R_CARD))
                            .bg(pal.surface_elevated)
                            .border_1()
                            .border_color(pal.border_hairline)
                            .items_center()
                            .justify_center()
                            .gap(px(8.0))
                            .child(
                                div()
                                    .size(px(38.0))
                                    .rounded(px(99.0))
                                    .bg(pal.accent_soft)
                                    .border_1()
                                    .border_color(pal.accent_border)
                                    .flex()
                                    .items_center()
                                    .justify_center()
                                    .child(lucide_svg("mouse", 18.0).text_color(pal.accent_text)),
                            )
                            .child(
                                div()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_BODY,
                                    ))
                                    .font_weight(FontWeight::SEMIBOLD)
                                    .text_color(pal.text_primary)
                                    .child(i18n::t_or(
                                        "",
                                        "尚未配置鼠标按键映射规则",
                                        "No Mouse Button Rules Yet",
                                    )),
                            )
                            .child(
                                div()
                                    .max_w(px(520.0))
                                    .text_center()
                                    .text_size(crate::typography::fpx(
                                        crate::typography::TYPE_CAPTION,
                                    ))
                                    .font_weight(FontWeight::MEDIUM)
                                    .text_color(pal.text_muted)
                                    .child(i18n::t_or(
                                        "",
                                        "例如：点击中键一键呼出应用专属超级面板、长按侧键 X1 截图识字，或在不同浏览器与编辑器中分配独立快捷键。",
                                        "For example, open the App-Specific Super Panel with middle-click, capture OCR on X1 long-press, or assign per-app shortcuts.",
                                    )),
                            )
                            .when(!form_open, |col| {
                                col.child(
                                    h_dir()
                                        .pt(px(4.0))
                                        .gap(px(8.0))
                                        .items_center()
                                        .justify_center()
                                        .flex_wrap()
                                        .child(
                                            std_button(
                                                "mr-empty-new",
                                                i18n::t_or_str(
                                                    "",
                                                    "新增鼠标映射",
                                                    "New Mouse Rule",
                                                ),
                                                BTN_H_COMPACT,
                                            )
                                            .primary()
                                            .icon(t3k_btn_icon("plus"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.ui_flags
                                                    .insert("mr_form_open".into(), true);
                                                this.reset_mouse_rule_draft(window, cx);
                                                cx.notify();
                                            })),
                                        )
                                        .child(
                                            std_button(
                                                "mr-empty-try-superpanel",
                                                i18n::t_or_str(
                                                    "",
                                                    "快捷试用：中键呼出超级面板",
                                                    "Quick Start: Middle Click -> Super Panel",
                                                ),
                                                BTN_H_COMPACT,
                                            )
                                            .outline()
                                            .icon(t3k_btn_icon("sparkles"))
                                            .on_click(cx.listener(|this, _, window, cx| {
                                                this.ui_flags
                                                    .insert("mr_form_open".into(), true);
                                                this.reset_mouse_rule_draft(window, cx);
                                                this.ui_strings.insert(
                                                    "mr_draft_button".into(),
                                                    "middle".into(),
                                                );
                                                this.ui_strings
                                                    .insert("mr_draft_mode".into(), "click".into());
                                                this.ui_strings.insert(
                                                    "mr_draft_target_kind".into(),
                                                    "superpanel".into(),
                                                );
                                                if let Some(inp) =
                                                    this.inputs.text_inputs.get("mr-rule-label").cloned()
                                                {
                                                    inp.update(cx, |s, cx| {
                                                        s.set_value(
                                                            i18n::t_or_str(
                                                                "",
                                                                "中键呼出超级面板",
                                                                "Middle Click Super Panel",
                                                            ),
                                                            window,
                                                            cx,
                                                        )
                                                    });
                                                }
                                                cx.notify();
                                            })),
                                        ),
                                )
                            })
                            .into_any_element()
                    } else {
                        let rules_all = rules.clone();
                        v_flex()
                            .child(flat_divider(pal))
                            .children(rules.into_iter().enumerate().map(|(i, rule)| {
                                let target_sum = format_mouse_target_summary(
                                    &rule,
                                    &workflows_for_list,
                                    &domains_for_list,
                                );
                                let type_badge = mouse_target_type_label(
                                    &rule.target_type,
                                    &rule.target_value,
                                );
                                let scope_badge = match normalize_mouse_scope_mode(&rule.scope_mode)
                                {
                                    "whitelist" => {
                                        let list = rule.apps.join(", ");
                                        fmt_bilingual(
                                            "仅 {{apps}}",
                                            "Only {{apps}}",
                                            &[("apps", list.as_str())],
                                        )
                                    }
                                    "blacklist" => {
                                        let list = rule.apps.join(", ");
                                        fmt_bilingual(
                                            "排除 {{apps}}",
                                            "Excl. {{apps}}",
                                            &[("apps", list.as_str())],
                                        )
                                    }
                                    _ => i18n::t_or_str("", "全局", "Global"),
                                };
                                let dev_badge = if rule.device_id.trim().is_empty() {
                                    None
                                } else {
                                    devices
                                        .iter()
                                        .find(|d| d.id == rule.device_id)
                                        .map(|d| d.name.clone())
                                        .filter(|s| !s.is_empty())
                                        .or_else(|| {
                                            if !rule.device_name.is_empty() {
                                                Some(rule.device_name.clone())
                                            } else {
                                                Some(rule.device_id.clone())
                                            }
                                        })
                                };
                                let show_note = !rule.label.is_empty()
                                    && !rule.label.eq_ignore_ascii_case(&target_sum)
                                    && !rule.label.eq_ignore_ascii_case(&rule.target_value);

                                let enabled_now = rule.enabled;
                                let rules_sw = rules_all.clone();
                                let rules_del = rules_all.clone();
                                let rule_ed = rule.clone();
                                let btn_lbl = mouse_button_label(&rule.button);
                                let mode_lbl = mouse_trigger_mode_label(&rule.trigger_mode);
                                let mods_now = rule.modifiers.clone();
                                let is_combo_tgt =
                                    normalize_mouse_target_type(&rule.target_type) == "combo";

                                div()
                                    .w_full()
                                    .px(px(6.0))
                                    .py(px(9.0))
                                    .rounded(px(R_CONTROL))
                                    .when(i > 0, |r| r.border_t_1().border_color(pal.divider))
                                    .hover(move |s| s.bg(pal.wash))
                                    .flex()
                                    .when(is_narrow, |d| d.flex_col())
                                    .when(!is_narrow, |d| {
                                        d.flex_row_dir().items_center().justify_between()
                                    })
                                    .gap(px(8.0))
                                    .child(
                                        h_dir()
                                            .flex_1()
                                            .min_w_0()
                                            .gap(px(7.0))
                                            .items_center()
                                            .flex_wrap()
                                            .children(mods_now.iter().map(|m| kbd_cap(m, pal)))
                                            .child(kbd_cap(btn_lbl, pal))
                                            .child(micro_tag(mode_lbl, false, pal))
                                            .child(
                                                lucide_svg(icon_chevron_forward(), 13.0)
                                                    .text_color(pal.text_muted),
                                            )
                                            .child(micro_tag(type_badge, true, pal))
                                            .child(if is_combo_tgt {
                                                kbd_combo(&target_sum, pal).into_any_element()
                                            } else {
                                                truncated_text_with_tooltip(
                                                    SharedString::from(format!("mr-rule-sum-{i}")),
                                                    target_sum,
                                                    crate::typography::TYPE_BODY,
                                                    FontWeight::SEMIBOLD,
                                                    if enabled_now {
                                                        pal.text_primary
                                                    } else {
                                                        pal.text_muted
                                                    },
                                                )
                                                .max_w(px(300.0))
                                                .into_any_element()
                                            })
                                            .child(micro_tag(scope_badge, false, pal))
                                            .when_some(dev_badge, |row, d_lbl| {
                                                row.child(micro_tag(d_lbl, false, pal))
                                            })
                                            .when(show_note, |row| {
                                                row.child(
                                                    truncated_text_with_tooltip(
                                                        SharedString::from(format!(
                                                            "mr-rule-lbl-{i}"
                                                        )),
                                                        format!("· {}", rule.label),
                                                        crate::typography::TYPE_CAPTION,
                                                        FontWeight::MEDIUM,
                                                        pal.text_muted,
                                                    )
                                                    .max_w(px(220.0)),
                                                )
                                            }),
                                    )
                                    .child(
                                        h_dir()
                                            .gap(px(5.0))
                                            .items_center()
                                            .flex_shrink_0()
                                            .child(
                                                Switch::new(SharedString::from(format!(
                                                    "mr-rule-sw-{i}"
                                                )))
                                                .checked(enabled_now)
                                                .on_change(cx.listener(move |this, next_en, _, cx| {
                                                    let mut next = rules_sw.clone();
                                                    if let Some(item) = next.get_mut(i) {
                                                        item.enabled = *next_en;
                                                    }
                                                    let rules_json: Vec<Value> = next
                                                        .iter()
                                                        .map(MouseRemapRule::to_json)
                                                        .collect();
                                                    let opt = json!({
                                                        "enabled": mr_enabled,
                                                        "suppressMiddleAutoScroll": suppress_mid_scroll,
                                                        "rules": rules_json,
                                                    });
                                                    this.commit_mouse_remapper_patch(
                                                        json!({ "rules": rules_json }),
                                                        opt,
                                                        if *next_en {
                                                            i18n::tr_zh_str("已启用该映射规则")
                                                        } else {
                                                            i18n::tr_zh_str("已停用该映射规则")
                                                        },
                                                        cx,
                                                    );
                                                })),
                                            )
                                            .child(
                                                icon_button(
                                                    SharedString::from(format!("mr-rule-ed-{i}")),
                                                    "pencil",
                                                    i18n::tr_zh_str("编辑此规则"),
                                                    BTN_H_COMPACT,
                                                )
                                                .on_click(cx.listener(move |this, _, window, cx| {
                                                    this.load_mouse_rule_into_draft(
                                                        i, &rule_ed, window, cx,
                                                    );
                                                    this.scroll_main_to_top();
                                                    cx.notify();
                                                })),
                                            )
                                            .child(
                                                ctrl_flat_trash_button(
                                                    SharedString::from(format!("mr-rule-del-{i}")),
                                                    i18n::tr_zh_str("删除规则"),
                                                    pal,
                                                )
                                                .on_click(cx.listener(move |this, _, _, cx| {
                                                    let mut next = rules_del.clone();
                                                    if i < next.len() {
                                                        next.remove(i);
                                                    }
                                                    let rules_json: Vec<Value> = next
                                                        .iter()
                                                        .map(MouseRemapRule::to_json)
                                                        .collect();
                                                    let opt = json!({
                                                        "enabled": mr_enabled,
                                                        "suppressMiddleAutoScroll": suppress_mid_scroll,
                                                        "rules": rules_json,
                                                    });
                                                    this.commit_mouse_remapper_patch(
                                                        json!({ "rules": rules_json }),
                                                        opt,
                                                        i18n::tr_zh_str("已删除该条映射规则"),
                                                        cx,
                                                    );
                                                })),
                                            ),
                                    )
                            }))
                            .into_any_element()
                    }),
            )
            .into_any_element()
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn mouse_button_modifiers_and_trigger_mode_format_consistently() {
        assert_eq!(normalize_mouse_button("Middle"), "middle");
        assert_eq!(normalize_mouse_button("MouseX1"), "x1");
        assert_eq!(normalize_mouse_button("forward"), "x2");
        assert_eq!(normalize_mouse_button("wheel_left"), "tilt_left");
        assert_eq!(normalize_mouse_button("TiltLeft"), "tilt_left");
        assert_eq!(normalize_mouse_button("WheelRight"), "tilt_right");

        // 横倾滚轮自动强制锁定为单击
        assert!(is_wheel_tilt_button("tilt_left"));
        assert!(is_wheel_tilt_button("tilt_right"));
        assert!(!is_wheel_tilt_button("x1"));
        assert_eq!(normalize_mouse_trigger_mode("long_press", "tilt_left"), "click");
        assert_eq!(normalize_mouse_trigger_mode("double_click", "tilt_right"), "click");
        assert_eq!(normalize_mouse_trigger_mode("long_press", "x1"), "long_press");
        assert_eq!(normalize_mouse_trigger_mode("double_click", "middle"), "double_click");

        // 修饰键严格去重并按 Ctrl -> Alt -> Shift 排序
        let mods = normalize_mouse_modifiers(&[
            "shift".into(),
            "CTRL".into(),
            "Alt".into(),
            "lctrl".into(),
        ]);
        assert_eq!(mods, vec!["Ctrl", "Alt", "Shift"]);

        assert_eq!(
            format_mouse_trigger_summary("middle", &[], "click"),
            "中键 · 单击"
        );
        assert_eq!(
            format_mouse_trigger_summary("x1", &["Alt".into(), "Ctrl".into()], "long_press"),
            "Ctrl + Alt + 侧键 X1 · 长按"
        );
        assert_eq!(
            format_mouse_trigger_summary("tilt_left", &["Shift".into()], "double_click"),
            "Shift + 滚轮左倾 · 单击"
        );
    }

    #[test]
    fn mouse_capture_helpers_handle_five_buttons_tilt_and_protect_left_right() {
        let bare = gpui_kit::Modifiers::default();
        let alt_ctrl = gpui_kit::Modifiers {
            control: true,
            alt: true,
            ..Default::default()
        };

        assert_eq!(
            capture_mouse_button_from_event(MouseButton::Middle, bare),
            Ok(("middle", vec![]))
        );
        assert_eq!(
            capture_mouse_button_from_event(
                MouseButton::Navigate(gpui_kit::NavigationDirection::Back),
                alt_ctrl,
            ),
            Ok(("x1", vec!["Ctrl".into(), "Alt".into()]))
        );
        assert_eq!(
            capture_mouse_button_from_event(
                MouseButton::Navigate(gpui_kit::NavigationDirection::Forward),
                bare,
            ),
            Ok(("x2", vec![]))
        );
        assert!(capture_mouse_button_from_event(MouseButton::Left, bare).is_err());
        assert!(capture_mouse_button_from_event(MouseButton::Right, alt_ctrl).is_err());

        assert_eq!(
            capture_mouse_wheel_tilt(-1.0, 0.0, bare),
            Some(("tilt_left", vec![]))
        );
        assert_eq!(
            capture_mouse_wheel_tilt(1.0, 0.2, alt_ctrl),
            Some(("tilt_right", vec!["Ctrl".into(), "Alt".into()]))
        );
        // 垂直滚动绝不误触发横向倾轮捕获
        assert_eq!(capture_mouse_wheel_tilt(0.0, 3.0, bare), None);
        assert_eq!(capture_mouse_wheel_tilt(0.5, 2.0, bare), None);
    }

    #[test]
    fn mouse_remap_rule_json_roundtrip_and_superpanel_preset_contract() {
        let rule = MouseRemapRule {
            id: "mr-sp-1".into(),
            enabled: true,
            label: "中键呼出超级面板".into(),
            button: "middle".into(),
            trigger_mode: "click".into(),
            modifiers: vec!["Alt".into(), "Ctrl".into()],
            long_press_ms: 420,
            double_click_ms: 300,
            scope_mode: "whitelist".into(),
            apps: vec!["Code.exe".into(), "chrome.exe".into(), "code.exe".into()],
            device_id: "VID_046D&PID_B023".into(),
            device_name: "Logitech Mouse (VID_046D&PID_B023)".into(),
            target_type: "builtin".into(),
            target_value: SUPERPANEL_BUILTIN_TARGET.into(),
            command_param: String::new(),
        };

        let serialized = rule.to_json();
        assert_eq!(serialized["name"], "中键呼出超级面板");
        assert_eq!(serialized["targetType"], "builtin");
        assert_eq!(serialized["targetValue"], "OpenSuperPanel");
        assert_eq!(serialized["modifiers"], json!(["ctrl", "alt"]));
        assert_eq!(serialized["appScopeMode"], "whitelist");
        assert_eq!(serialized["apps"], json!(["code.exe", "chrome.exe"]));
        assert_eq!(serialized["deviceFilter"], "VID_046D&PID_B023");
        assert_eq!(serialized["longPressMs"], 420);
        assert_eq!(serialized["doubleClickMs"], 300);

        let parsed = MouseRemapRule::from_json(&serialized).expect("roundtrip parse");
        assert_eq!(parsed.id, "mr-sp-1");
        assert_eq!(parsed.label, "中键呼出超级面板");
        assert_eq!(parsed.button, "middle");
        assert_eq!(parsed.trigger_mode, "click");
        assert_eq!(parsed.modifiers, vec!["Ctrl", "Alt"]);
        assert_eq!(parsed.scope_mode, "whitelist");
        assert_eq!(parsed.apps, vec!["code.exe", "chrome.exe"]);
        assert_eq!(parsed.device_id, "VID_046D&PID_B023");
        assert_eq!(parsed.long_press_ms, 420);
        assert_eq!(parsed.double_click_ms, 300);
        assert!(is_superpanel_target(&parsed.target_type, &parsed.target_value));
        assert_eq!(rule_to_ui_target_kind(&parsed), "superpanel");

        let domains = std::collections::HashMap::new();
        assert_eq!(
            format_mouse_target_summary(&parsed, &[], &domains),
            "呼出应用专属超级面板"
        );

        // 校验重复规则检测（含自身排除）
        let rules = vec![parsed.clone()];
        assert_eq!(find_duplicate_mouse_rule_index(&rules, &parsed, None), Some(0));
        assert_eq!(find_duplicate_mouse_rule_index(&rules, &parsed, Some(0)), None);

        let mut diff_dev = parsed.clone();
        diff_dev.device_id = "VID_1532&PID_0099".into();
        assert_eq!(find_duplicate_mouse_rule_index(&rules, &diff_dev, None), None);
    }

    #[test]
    fn mouse_devices_and_state_parser_and_embedded_icons_are_valid() {
        use crate::assets_icons::{t3k_icon_path, Tools3000Assets};
        use gpui_kit::AssetSource as _;

        let dev_payload = json!({
            "success": true,
            "activeDeviceId": "VID_046D&PID_B023",
            "devices": [
                {
                    "deviceId": "VID_046D&PID_B023",
                    "vendorName": "Logitech",
                    "displayName": "Logitech Mouse (VID_046D&PID_B023)",
                    "isActive": true
                },
                {
                    "deviceId": "VID_1532&PID_0099",
                    "vendorName": "Razer",
                    "displayName": "Razer Mouse (VID_1532&PID_0099)",
                    "isActive": false
                },
                { "deviceId": "VID_046D&PID_B023", "displayName": "Duplicate Ignored" }
            ]
        });
        let devices = parse_mouse_devices(Some(&dev_payload));
        assert_eq!(devices.len(), 2);
        assert_eq!(devices[0].id, "VID_046D&PID_B023");
        assert_eq!(devices[0].name, "Logitech Mouse (VID_046D&PID_B023)");
        assert!(devices[0].is_active);
        assert_eq!(devices[1].id, "VID_1532&PID_0099");
        assert!(!devices[1].is_active);

        let state_payload = json!({
            "enabled": true,
            "suppressMiddleAutoScroll": true,
            "rules": [
                {
                    "id": "r1",
                    "button": "x2",
                    "triggerMode": "double_click",
                    "targetType": "workflow",
                    "workflowId": "preset.clean_pdf_copy"
                }
            ]
        });
        let (en, sup, rules) = parse_mouse_remapper_state(Some(&state_payload));
        assert!(en);
        assert!(sup);
        assert_eq!(rules.len(), 1);
        assert_eq!(rules[0].button, "x2");
        assert_eq!(rules[0].trigger_mode, "double_click");
        assert_eq!(rules[0].target_type, "workflow");
        assert_eq!(rules[0].target_value, "preset.clean_pdf_copy");

        assert_eq!(F13_TO_F24_KEYS.len(), 12);
        assert_eq!(F13_TO_F24_KEYS[0], "F13");
        assert_eq!(F13_TO_F24_KEYS[11], "F24");

        for icon in [
            "mouse",
            "mouse-pointer-click",
            "keyboard",
            "keyboard-remap",
            "shield-check",
            "sparkles",
            "refresh-cw",
            "zap",
            "pencil",
            "trash-2",
            "plus",
            "x",
            "check",
            "chevron-up",
            "chevron-down",
        ] {
            let p = t3k_icon_path(icon);
            assert!(
                Tools3000Assets.load(p.as_ref()).expect("load").is_some(),
                "icon {icon} must exist in Tools3000Assets"
            );
        }
    }
}
