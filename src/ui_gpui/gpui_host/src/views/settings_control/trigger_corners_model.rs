// ─────────────────────────────────────────────────────────────────────────────
// settings_control/trigger_corners_model.rs — 屏幕触发角与贴边 8 热区 × 6 模态 × 多屏模型 (SSOT)
//
// 职责：
//   - 定义 8 大屏幕热区（4 角 + 4 边）、6 大交互模态与 3 组滚轮成对预设；
//   - 解析 `hotcorner.getSettings` 返回的 `shared` / `monitors` / `detectedMonitors` / 兼容旧 `corners`；
//   - 构造 `zoneUpdate` / `zoneBatchUpdate` / `clearZone` / `monitorOverride` RPC 载荷并执行乐观本地更新；
//   - 全量纯函数设计，自带完备单元测试，0 行触碰 settings_view.rs。
//
// 版权声明: Copyright (c) 2026 Yy1 (yuan278501381). All rights reserved.
// ─────────────────────────────────────────────────────────────────────────────

use std::collections::HashMap;

use serde_json::{json, Value};

use super::trigger_corners::{
    parse_hotcorner_action, parse_hotcorner_raw_string, HotCornerActionKind, ParsedHotCornerAction,
};
use super::MAX_BUILTIN_COMMAND_ID;

pub(super) const SHARED_MONITOR_SCOPE: &str = "__shared__";
pub(super) const UI_KEY_MONITOR_SCOPE: &str = "hc_monitor_scope";
pub(super) const UI_KEY_ZONE: &str = "hc_zone";
pub(super) const UI_KEY_TRIGGER: &str = "hc_trigger";
pub(super) const UI_KEY_HOVER_ZONE: &str = "hc_hover_zone";

#[derive(Debug, Clone, Copy)]
pub(super) struct HotZoneSpec {
    pub(super) key: &'static str,
    pub(super) label_zh: &'static str,
    pub(super) label_en: &'static str,
    pub(super) is_corner: bool,
}

pub(super) const HOT_ZONES: &[HotZoneSpec] = &[
    HotZoneSpec { key: "topLeft", label_zh: "左上角", label_en: "Top-Left", is_corner: true },
    HotZoneSpec { key: "topEdge", label_zh: "上边缘", label_en: "Top Edge", is_corner: false },
    HotZoneSpec { key: "topRight", label_zh: "右上角", label_en: "Top-Right", is_corner: true },
    HotZoneSpec { key: "leftEdge", label_zh: "左边缘", label_en: "Left Edge", is_corner: false },
    HotZoneSpec { key: "rightEdge", label_zh: "右边缘", label_en: "Right Edge", is_corner: false },
    HotZoneSpec { key: "bottomLeft", label_zh: "左下角", label_en: "Bottom-Left", is_corner: true },
    HotZoneSpec { key: "bottomEdge", label_zh: "下边缘", label_en: "Bottom Edge", is_corner: false },
    HotZoneSpec { key: "bottomRight", label_zh: "右下角", label_en: "Bottom-Right", is_corner: true },
];

#[derive(Debug, Clone, Copy)]
pub(super) struct HotTriggerSpec {
    pub(super) key: &'static str,
    pub(super) label_zh: &'static str,
    pub(super) label_en: &'static str,
    pub(super) icon: &'static str,
}

pub(super) const HOT_TRIGGERS: &[HotTriggerSpec] = &[
    HotTriggerSpec { key: "hover", label_zh: "悬停", label_en: "Hover", icon: "navigation" },
    HotTriggerSpec { key: "leftClick", label_zh: "左键", label_en: "Left Click", icon: "mouse-pointer-click" },
    HotTriggerSpec { key: "rightClick", label_zh: "右键", label_en: "Right Click", icon: "mouse" },
    HotTriggerSpec { key: "middleClick", label_zh: "中键", label_en: "Middle Click", icon: "disc" },
    HotTriggerSpec { key: "wheelUp", label_zh: "上滚", label_en: "Wheel Up", icon: "arrow-up" },
    HotTriggerSpec { key: "wheelDown", label_zh: "下滚", label_en: "Wheel Down", icon: "arrow-down" },
];

#[derive(Debug, Clone, Copy)]
pub(super) struct WheelPairPreset {
    pub(super) id: &'static str,
    pub(super) title_zh: &'static str,
    pub(super) title_en: &'static str,
    pub(super) desc_zh: &'static str,
    pub(super) desc_en: &'static str,
    pub(super) up_hotkey: &'static str,
    pub(super) down_hotkey: &'static str,
}

pub(super) const WHEEL_PAIR_PRESETS: &[WheelPairPreset] = &[
    WheelPairPreset {
        id: "volume",
        title_zh: "调节系统音量",
        title_en: "Volume Control",
        desc_zh: "上滚增大 · 下滚减小",
        desc_en: "Up Louder · Down Quieter",
        up_hotkey: "VolumeUp",
        down_hotkey: "VolumeDown",
    },
    WheelPairPreset {
        id: "desktop",
        title_zh: "切换虚拟桌面",
        title_en: "Virtual Desktops",
        desc_zh: "上滚左桌面 · 下滚右桌面",
        desc_en: "Up Prev · Down Next",
        up_hotkey: "Ctrl+Win+Left",
        down_hotkey: "Ctrl+Win+Right",
    },
    WheelPairPreset {
        id: "window",
        title_zh: "切换应用窗口",
        title_en: "Switch Windows",
        desc_zh: "上滚上一窗 · 下滚下一窗",
        desc_en: "Up Prev · Down Next",
        up_hotkey: "Alt+Shift+Tab",
        down_hotkey: "Alt+Tab",
    },
];

#[derive(Debug, Clone, PartialEq, Eq)]
pub(super) struct DetectedMonitorItem {
    pub(super) id: String,
    pub(super) display_name: String,
    pub(super) index: usize,
    pub(super) is_primary: bool,
    pub(super) left: i64,
    pub(super) top: i64,
    pub(super) width: i64,
    pub(super) height: i64,
}

#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub(super) enum MonitorScopeModeUi {
    Inherit,
    Custom,
    Disabled,
}

impl MonitorScopeModeUi {
    pub(super) fn from_str(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "custom" => Self::Custom,
            "disabled" => Self::Disabled,
            _ => Self::Inherit,
        }
    }

    pub(super) fn as_str(self) -> &'static str {
        match self {
            Self::Inherit => "inherit",
            Self::Custom => "custom",
            Self::Disabled => "disabled",
        }
    }
}

pub(super) fn find_zone_spec(key: &str) -> &'static HotZoneSpec {
    HOT_ZONES
        .iter()
        .find(|z| z.key == key)
        .unwrap_or(&HOT_ZONES[0])
}

pub(super) fn find_trigger_spec(key: &str) -> &'static HotTriggerSpec {
    HOT_TRIGGERS
        .iter()
        .find(|t| t.key == key)
        .unwrap_or(&HOT_TRIGGERS[0])
}

pub(super) fn parse_detected_monitors(domains: &HashMap<String, Value>) -> Vec<DetectedMonitorItem> {
    let Some(arr) = domains
        .get("hotcorner")
        .and_then(|d| d.get("detectedMonitors"))
        .and_then(Value::as_array)
    else {
        return Vec::new();
    };
    let mut out = Vec::with_capacity(arr.len());
    for (idx, item) in arr.iter().enumerate() {
        let Some(obj) = item.as_object() else { continue };
        let id = obj
            .get("id")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from);
        let Some(id) = id else { continue };
        let display_name = obj
            .get("displayName")
            .and_then(Value::as_str)
            .map(str::trim)
            .filter(|s| !s.is_empty())
            .map(String::from)
            .unwrap_or_else(|| format!("Display {}", idx + 1));
        out.push(DetectedMonitorItem {
            id,
            display_name,
            index: obj.get("index").and_then(Value::as_u64).unwrap_or((idx + 1) as u64) as usize,
            is_primary: obj.get("isPrimary").and_then(Value::as_bool).unwrap_or(false),
            left: obj.get("left").and_then(Value::as_i64).unwrap_or(0),
            top: obj.get("top").and_then(Value::as_i64).unwrap_or(0),
            width: obj.get("width").and_then(Value::as_i64).unwrap_or(0),
            height: obj.get("height").and_then(Value::as_i64).unwrap_or(0),
        });
    }
    out
}

pub(super) fn resolve_monitor_scope_mode(
    domains: &HashMap<String, Value>,
    monitor_id: &str,
) -> MonitorScopeModeUi {
    if monitor_id.is_empty() || monitor_id == SHARED_MONITOR_SCOPE {
        return MonitorScopeModeUi::Inherit;
    }
    domains
        .get("hotcorner")
        .and_then(|d| d.get("monitors"))
        .and_then(|m| m.get(monitor_id))
        .and_then(|ov| ov.get("mode"))
        .and_then(Value::as_str)
        .map(MonitorScopeModeUi::from_str)
        .unwrap_or(MonitorScopeModeUi::Inherit)
}

pub(super) fn parse_action_value(val: &Value) -> ParsedHotCornerAction {
    if let Some(s) = val.as_str() {
        return parse_hotcorner_raw_string(s, "");
    }
    let Some(obj) = val.as_object() else {
        return ParsedHotCornerAction::none();
    };
    let at = obj
        .get("actionType")
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_ascii_lowercase();
    let param = obj
        .get("commandParam")
        .or_else(|| obj.get("builtinParam"))
        .or_else(|| obj.get("programArgs"))
        .or_else(|| obj.get("args"))
        .and_then(Value::as_str)
        .unwrap_or("")
        .trim()
        .to_string();

    match at.as_str() {
        "none" => ParsedHotCornerAction::none(),
        "hotkey" | "keystroke" | "keys" => {
            let ks = obj
                .get("keyStroke")
                .or_else(|| obj.get("hotkey"))
                .or_else(|| obj.get("value"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let clean = ks
                .strip_prefix("hotkey:")
                .or_else(|| ks.strip_prefix("keys:"))
                .unwrap_or(ks)
                .trim();
            if clean.is_empty() {
                ParsedHotCornerAction::none()
            } else {
                ParsedHotCornerAction {
                    kind: HotCornerActionKind::Hotkey,
                    hotkey: clean.to_string(),
                    ..ParsedHotCornerAction::none()
                }
            }
        }
        "run" | "program" => {
            let raw = obj
                .get("programPath")
                .or_else(|| obj.get("path"))
                .or_else(|| obj.get("value"))
                .or_else(|| obj.get("action"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let clean = raw
                .strip_prefix("run:")
                .or_else(|| raw.strip_prefix("RUN:"))
                .unwrap_or(raw)
                .trim();
            if clean.is_empty() {
                ParsedHotCornerAction::none()
            } else {
                ParsedHotCornerAction {
                    kind: HotCornerActionKind::Run,
                    program_path: clean.to_string(),
                    param,
                    ..ParsedHotCornerAction::none()
                }
            }
        }
        "shell" => {
            let raw = obj
                .get("shellCommand")
                .or_else(|| obj.get("command"))
                .or_else(|| obj.get("value"))
                .or_else(|| obj.get("action"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let clean = raw
                .strip_prefix("shell:")
                .or_else(|| raw.strip_prefix("SHELL:"))
                .unwrap_or(raw)
                .trim();
            if clean.is_empty() {
                ParsedHotCornerAction::none()
            } else {
                ParsedHotCornerAction {
                    kind: HotCornerActionKind::Shell,
                    shell_cmd: clean.to_string(),
                    ..ParsedHotCornerAction::none()
                }
            }
        }
        "lua" => {
            let raw = obj
                .get("luaScript")
                .or_else(|| obj.get("script"))
                .or_else(|| obj.get("value"))
                .or_else(|| obj.get("action"))
                .and_then(Value::as_str)
                .unwrap_or("")
                .trim();
            let clean = raw
                .strip_prefix("lua:")
                .or_else(|| raw.strip_prefix("LUA:"))
                .unwrap_or(raw)
                .trim();
            if clean.is_empty() {
                ParsedHotCornerAction::none()
            } else {
                ParsedHotCornerAction {
                    kind: HotCornerActionKind::Lua,
                    lua_script: clean.to_string(),
                    ..ParsedHotCornerAction::none()
                }
            }
        }
        _ => {
            if let Some(idx) = obj.get("commandIndex").and_then(Value::as_i64) {
                if (0..=MAX_BUILTIN_COMMAND_ID).contains(&idx) {
                    return ParsedHotCornerAction {
                        kind: HotCornerActionKind::Builtin,
                        builtin_idx: idx,
                        param,
                        ..ParsedHotCornerAction::none()
                    };
                }
            }
            if let Some(raw_cmd) = obj
                .get("action")
                .or_else(|| obj.get("value"))
                .and_then(Value::as_str)
            {
                return parse_hotcorner_raw_string(raw_cmd, &param);
            }
            ParsedHotCornerAction::none()
        }
    }
}

/// 读取当前作用域（共用或单屏）下指定热区 + 指定交互模态的生效动作
pub(super) fn parse_hotzone_action(
    domains: &HashMap<String, Value>,
    scope_monitor_id: &str,
    zone_key: &str,
    trigger_key: &str,
) -> ParsedHotCornerAction {
    let Some(hdom) = domains.get("hotcorner") else {
        return ParsedHotCornerAction::none();
    };
    let is_shared = scope_monitor_id.is_empty() || scope_monitor_id == SHARED_MONITOR_SCOPE;
    let profile_val = if is_shared {
        hdom.get("shared")
    } else {
        let mode = resolve_monitor_scope_mode(domains, scope_monitor_id);
        match mode {
            MonitorScopeModeUi::Disabled => return ParsedHotCornerAction::none(),
            MonitorScopeModeUi::Custom => hdom
                .get("monitors")
                .and_then(|m| m.get(scope_monitor_id))
                .and_then(|ov| ov.get("zones")),
            MonitorScopeModeUi::Inherit => hdom.get("shared"),
        }
    };

    if let Some(slot_val) = profile_val
        .and_then(|p| p.get(zone_key))
        .and_then(|z| z.get(trigger_key))
    {
        return parse_action_value(slot_val);
    }

    // 向下兼容仅有旧版 corners.{topLeft..bottomRight} 的响应结构
    if trigger_key == "hover" && matches!(zone_key, "topLeft" | "topRight" | "bottomLeft" | "bottomRight") {
        return parse_hotcorner_action(domains, zone_key);
    }
    ParsedHotCornerAction::none()
}

/// 读取是否启用多屏共享边避让（默认 true，与 C++ HotCornerEngine 对齐）
pub(super) fn resolve_ignore_shared_edges(domains: &HashMap<String, Value>) -> bool {
    domains
        .get("hotcorner")
        .and_then(|d| d.get("ignoreSharedEdges"))
        .and_then(Value::as_bool)
        .unwrap_or(true)
}

/// 某块物理显示器上 8 个热区的共享拼缝避让状态掩码（与 C++ `isSharedMonitorBoundary` 几何对齐）
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub(super) struct SharedBoundaryMask {
    pub(super) top_left: bool,
    pub(super) top_edge: bool,
    pub(super) top_right: bool,
    pub(super) left_edge: bool,
    pub(super) right_edge: bool,
    pub(super) bottom_left: bool,
    pub(super) bottom_edge: bool,
    pub(super) bottom_right: bool,
}

impl SharedBoundaryMask {
    pub(super) fn is_blocked(&self, zone_key: &str) -> bool {
        match zone_key {
            "topLeft" => self.top_left,
            "topEdge" => self.top_edge,
            "topRight" => self.top_right,
            "leftEdge" => self.left_edge,
            "rightEdge" => self.right_edge,
            "bottomLeft" => self.bottom_left,
            "bottomEdge" => self.bottom_edge,
            "bottomRight" => self.bottom_right,
            _ => false,
        }
    }

    pub(super) fn any_blocked(&self) -> bool {
        self.top_left
            || self.top_edge
            || self.top_right
            || self.left_edge
            || self.right_edge
            || self.bottom_left
            || self.bottom_edge
            || self.bottom_right
    }
}

/// 基于真实桌面虚拟坐标判定目标显示器哪些边/角位于相邻屏拼缝上（仅当 `ignore_shared_edges == true` 且多屏坐标不重叠时生效）
pub(super) fn detect_shared_boundary_zones(
    target: &DetectedMonitorItem,
    all_monitors: &[DetectedMonitorItem],
    ignore_shared_edges: bool,
) -> SharedBoundaryMask {
    if !ignore_shared_edges || all_monitors.len() <= 1 || target.width <= 8 || target.height <= 8 {
        return SharedBoundaryMask::default();
    }

    let left = target.left;
    let top = target.top;
    let right = target.left + target.width;
    let bottom = target.top + target.height;
    let cx = left + target.width / 2;
    let cy = top + target.height / 2;

    // 过滤出有效且非自身、非同起点重叠占位（如旧测试未传 left/top 全为 0）的邻居显示器
    let neighbors: Vec<&DetectedMonitorItem> = all_monitors
        .iter()
        .filter(|other| {
            if other.width <= 8 || other.height <= 8 {
                return false;
            }
            if other.id == target.id && other.left == left && other.top == top {
                return false;
            }
            let o_right = other.left + other.width;
            let o_bottom = other.top + other.height;
            let inter_w = right.min(o_right) - left.max(other.left);
            let inter_h = bottom.min(o_bottom) - top.max(other.top);
            // 物理拼接的显示器内部不应大面积重叠；若完全重叠说明缺乏有效拓扑坐标
            !(inter_w > 16 && inter_h > 16)
        })
        .collect();

    if neighbors.is_empty() {
        return SharedBoundaryMask::default();
    }

    let probe_hits_neighbor = |px_i: i64, py_i: i64| -> bool {
        neighbors.iter().any(|other| {
            px_i >= other.left
                && px_i < other.left + other.width
                && py_i >= other.top
                && py_i < other.top + other.height
        })
    };

    const PROBE_OFFSET: i64 = 4;

    // 边缘除中点外同步探测 30% / 70% 采样点，精准覆盖错位上下/左右拼接屏
    let qx1 = left + target.width * 3 / 10;
    let qx2 = left + target.width * 7 / 10;
    let qy1 = top + target.height * 3 / 10;
    let qy2 = top + target.height * 7 / 10;

    SharedBoundaryMask {
        top_left: probe_hits_neighbor(left - PROBE_OFFSET, top + 1)
            || probe_hits_neighbor(left + 1, top - PROBE_OFFSET)
            || probe_hits_neighbor(left - PROBE_OFFSET, top - PROBE_OFFSET),
        top_right: probe_hits_neighbor(right + PROBE_OFFSET - 1, top + 1)
            || probe_hits_neighbor(right - 2, top - PROBE_OFFSET)
            || probe_hits_neighbor(right + PROBE_OFFSET - 1, top - PROBE_OFFSET),
        bottom_left: probe_hits_neighbor(left - PROBE_OFFSET, bottom - 2)
            || probe_hits_neighbor(left + 1, bottom + PROBE_OFFSET - 1)
            || probe_hits_neighbor(left - PROBE_OFFSET, bottom + PROBE_OFFSET - 1),
        bottom_right: probe_hits_neighbor(right + PROBE_OFFSET - 1, bottom - 2)
            || probe_hits_neighbor(right - 2, bottom + PROBE_OFFSET - 1)
            || probe_hits_neighbor(right + PROBE_OFFSET - 1, bottom + PROBE_OFFSET - 1),
        top_edge: probe_hits_neighbor(cx, top - PROBE_OFFSET)
            || probe_hits_neighbor(qx1, top - PROBE_OFFSET)
            || probe_hits_neighbor(qx2, top - PROBE_OFFSET),
        bottom_edge: probe_hits_neighbor(cx, bottom + PROBE_OFFSET - 1)
            || probe_hits_neighbor(qx1, bottom + PROBE_OFFSET - 1)
            || probe_hits_neighbor(qx2, bottom + PROBE_OFFSET - 1),
        left_edge: probe_hits_neighbor(left - PROBE_OFFSET, cy)
            || probe_hits_neighbor(left - PROBE_OFFSET, qy1)
            || probe_hits_neighbor(left - PROBE_OFFSET, qy2),
        right_edge: probe_hits_neighbor(right + PROBE_OFFSET - 1, cy)
            || probe_hits_neighbor(right + PROBE_OFFSET - 1, qy1)
            || probe_hits_neighbor(right + PROBE_OFFSET - 1, qy2),
    }
}

/// 收集某热区在当前作用域下全部已绑定的交互模态与动作（按 `HOT_TRIGGERS` 稳定顺序）
pub(super) fn collect_zone_bindings(
    domains: &HashMap<String, Value>,
    scope_monitor_id: &str,
    zone_key: &str,
) -> Vec<(&'static HotTriggerSpec, ParsedHotCornerAction)> {
    let mut out = Vec::new();
    for trig in HOT_TRIGGERS {
        let parsed = parse_hotzone_action(domains, scope_monitor_id, zone_key, trig.key);
        if parsed.kind != HotCornerActionKind::None {
            out.push((trig, parsed));
        }
    }
    out
}

/// 统计某热区在当前作用域下已绑定动作的模态总数与首个非空动作
pub(super) fn summarize_zone_bindings(
    domains: &HashMap<String, Value>,
    scope_monitor_id: &str,
    zone_key: &str,
) -> (usize, Option<(&'static HotTriggerSpec, ParsedHotCornerAction)>) {
    let all = collect_zone_bindings(domains, scope_monitor_id, zone_key);
    let count = all.len();
    let first = all.into_iter().next();
    (count, first)
}

/// 构造 `hotcorner.updateSettings` 单热区单模态补丁
pub(super) fn build_zone_update_payload(
    scope_monitor_id: &str,
    zone_key: &str,
    trigger_key: &str,
    action_json: Value,
) -> Value {
    let mut zu = json!({
        "zone": zone_key,
        "trigger": trigger_key,
        "action": action_json,
    });
    if !scope_monitor_id.is_empty() && scope_monitor_id != SHARED_MONITOR_SCOPE {
        if let Some(m) = zu.as_object_mut() {
            m.insert("monitorId".into(), json!(scope_monitor_id));
        }
    }
    json!({ "zoneUpdate": zu })
}

/// 构造 `hotcorner.updateSettings` 单热区多模态批量补丁（滚轮成对预设）
pub(super) fn build_zone_batch_update_payload(
    scope_monitor_id: &str,
    zone_key: &str,
    triggers_obj: Value,
) -> Value {
    let mut zbu = json!({
        "zone": zone_key,
        "triggers": triggers_obj,
    });
    if !scope_monitor_id.is_empty() && scope_monitor_id != SHARED_MONITOR_SCOPE {
        if let Some(m) = zbu.as_object_mut() {
            m.insert("monitorId".into(), json!(scope_monitor_id));
        }
    }
    json!({ "zoneBatchUpdate": zbu })
}

/// 构造清空整个热区（6 模态全清空）的补丁
pub(super) fn build_clear_zone_payload(scope_monitor_id: &str, zone_key: &str) -> Value {
    let mut cz = json!({ "zone": zone_key });
    if !scope_monitor_id.is_empty() && scope_monitor_id != SHARED_MONITOR_SCOPE {
        if let Some(m) = cz.as_object_mut() {
            m.insert("monitorId".into(), json!(scope_monitor_id));
        }
    }
    json!({ "clearZone": cz })
}

/// 构造单显示器作用域三态切换（或从共用复制）补丁
pub(super) fn build_monitor_override_payload(
    monitor_id: &str,
    mode: MonitorScopeModeUi,
    copy_from_shared: bool,
) -> Value {
    json!({
        "monitorOverride": {
            "monitorId": monitor_id,
            "mode": mode.as_str(),
            "copyFromShared": copy_from_shared,
        }
    })
}

/// 在本地 `domains["hotcorner"]` 上执行乐观更新，确保点击瞬间零延迟刷新 UI
pub(super) fn apply_optimistic_zone_action(
    dom: &mut Value,
    scope_monitor_id: &str,
    zone_key: &str,
    trigger_key: &str,
    action_json: Value,
) {
    if !dom.is_object() {
        *dom = json!({});
    }
    let root = dom.as_object_mut().expect("object");
    let is_shared = scope_monitor_id.is_empty() || scope_monitor_id == SHARED_MONITOR_SCOPE;
    if is_shared {
        let shared = root
            .entry("shared")
            .or_insert_with(|| json!({}));
        if !shared.is_object() {
            *shared = json!({});
        }
        let z = shared
            .as_object_mut()
            .unwrap()
            .entry(zone_key.to_string())
            .or_insert_with(|| json!({}));
        if !z.is_object() {
            *z = json!({});
        }
        z.as_object_mut()
            .unwrap()
            .insert(trigger_key.to_string(), action_json.clone());
        if trigger_key == "hover" && matches!(zone_key, "topLeft" | "topRight" | "bottomLeft" | "bottomRight") {
            let corners = root.entry("corners").or_insert_with(|| json!({}));
            if !corners.is_object() {
                *corners = json!({});
            }
            corners
                .as_object_mut()
                .unwrap()
                .insert(zone_key.to_string(), action_json);
        }
    } else {
        let shared_clone = root.get("shared").cloned().unwrap_or_else(|| json!({}));
        let monitors = root.entry("monitors").or_insert_with(|| json!({}));
        if !monitors.is_object() {
            *monitors = json!({});
        }
        let ov = monitors
            .as_object_mut()
            .unwrap()
            .entry(scope_monitor_id.to_string())
            .or_insert_with(|| json!({ "mode": "custom", "zones": shared_clone }));
        if !ov.is_object() {
            *ov = json!({ "mode": "custom", "zones": json!({}) });
        }
        let ov_map = ov.as_object_mut().unwrap();
        ov_map.insert("mode".into(), json!("custom"));
        let zones = ov_map.entry("zones").or_insert_with(|| json!({}));
        if !zones.is_object() {
            *zones = json!({});
        }
        let z = zones
            .as_object_mut()
            .unwrap()
            .entry(zone_key.to_string())
            .or_insert_with(|| json!({}));
        if !z.is_object() {
            *z = json!({});
        }
        z.as_object_mut()
            .unwrap()
            .insert(trigger_key.to_string(), action_json);
    }
}

pub(super) fn apply_optimistic_clear_zone(
    dom: &mut Value,
    scope_monitor_id: &str,
    zone_key: &str,
) {
    let none_obj = json!({
        "actionType": "none",
        "commandIndex": -1,
        "keyStroke": "",
        "commandParam": "",
    });
    for trig in HOT_TRIGGERS {
        apply_optimistic_zone_action(dom, scope_monitor_id, zone_key, trig.key, none_obj.clone());
    }
}

#[cfg(test)]
mod tests {
    use super::*;

    #[test]
    fn eight_zones_and_six_triggers_cover_full_matrix() {
        assert_eq!(HOT_ZONES.len(), 8);
        assert_eq!(HOT_TRIGGERS.len(), 6);
        assert_eq!(HOT_ZONES.iter().filter(|z| z.is_corner).count(), 4);
        assert_eq!(HOT_ZONES.iter().filter(|z| !z.is_corner).count(), 4);
        assert_eq!(WHEEL_PAIR_PRESETS.len(), 3);
    }

    #[test]
    fn parse_hotzone_supports_shared_custom_disabled_and_legacy_corners() {
        let mut domains = HashMap::new();
        domains.insert(
            "hotcorner".to_string(),
            json!({
                "enabled": true,
                "shared": {
                    "rightEdge": {
                        "wheelUp": { "actionType": "hotkey", "keyStroke": "VolumeUp" },
                        "wheelDown": { "actionType": "hotkey", "keyStroke": "VolumeDown" }
                    }
                },
                "monitors": {
                    "display1": { "mode": "disabled", "zones": {} },
                    "display2": {
                        "mode": "custom",
                        "zones": {
                            "rightEdge": {
                                "leftClick": { "actionType": "builtin", "commandIndex": 10 }
                            }
                        }
                    }
                },
                "corners": {
                    "topLeft": { "actionType": "hotkey", "keyStroke": "Win+Tab" }
                }
            }),
        );

        // 共用右边缘滚轮
        let up = parse_hotzone_action(&domains, SHARED_MONITOR_SCOPE, "rightEdge", "wheelUp");
        assert_eq!(up.kind, HotCornerActionKind::Hotkey);
        assert_eq!(up.hotkey, "VolumeUp");

        // 禁用屏恒返回 None
        let dis = parse_hotzone_action(&domains, "display1", "rightEdge", "wheelUp");
        assert_eq!(dis.kind, HotCornerActionKind::None);

        // 独立屏读取自己的配置，不串读共用
        let custom_click = parse_hotzone_action(&domains, "display2", "rightEdge", "leftClick");
        assert_eq!(custom_click.kind, HotCornerActionKind::Builtin);
        assert_eq!(custom_click.builtin_idx, 10);
        let custom_wheel = parse_hotzone_action(&domains, "display2", "rightEdge", "wheelUp");
        assert_eq!(custom_wheel.kind, HotCornerActionKind::None);

        // 继承屏直接回退到共用
        let inherit_up = parse_hotzone_action(&domains, "display3", "rightEdge", "wheelUp");
        assert_eq!(inherit_up.hotkey, "VolumeUp");

        // 旧版 corners 向下兼容
        let legacy_tl = parse_hotzone_action(&domains, SHARED_MONITOR_SCOPE, "topLeft", "hover");
        assert_eq!(legacy_tl.kind, HotCornerActionKind::Hotkey);
        assert_eq!(legacy_tl.hotkey, "Win+Tab");

        let (cnt, first) = summarize_zone_bindings(&domains, SHARED_MONITOR_SCOPE, "rightEdge");
        assert_eq!(cnt, 2);
        assert_eq!(first.unwrap().0.key, "wheelUp");
    }

    #[test]
    fn rpc_payload_builders_and_optimistic_updates_match_backend_contract() {
        let p_shared = build_zone_update_payload(
            SHARED_MONITOR_SCOPE,
            "rightEdge",
            "leftClick",
            json!({ "actionType": "builtin", "commandIndex": 16 }),
        );
        assert!(p_shared["zoneUpdate"].get("monitorId").is_none());
        assert_eq!(p_shared["zoneUpdate"]["zone"], "rightEdge");
        assert_eq!(p_shared["zoneUpdate"]["trigger"], "leftClick");

        let p_mon = build_zone_batch_update_payload(
            "mon_a",
            "leftEdge",
            json!({
                "wheelUp": { "actionType": "hotkey", "keyStroke": "VolumeUp" },
                "wheelDown": { "actionType": "hotkey", "keyStroke": "VolumeDown" }
            }),
        );
        assert_eq!(p_mon["zoneBatchUpdate"]["monitorId"], "mon_a");
        assert_eq!(p_mon["zoneBatchUpdate"]["triggers"]["wheelUp"]["keyStroke"], "VolumeUp");

        let mut dom = json!({});
        apply_optimistic_zone_action(
            &mut dom,
            "mon_a",
            "topRight",
            "middleClick",
            json!({ "actionType": "shell", "shellCommand": "wt.exe" }),
        );
        let mut map = HashMap::new();
        map.insert("hotcorner".to_string(), dom.clone());
        let parsed = parse_hotzone_action(&map, "mon_a", "topRight", "middleClick");
        assert_eq!(parsed.kind, HotCornerActionKind::Shell);
        assert_eq!(parsed.shell_cmd, "wt.exe");

        apply_optimistic_clear_zone(&mut dom, "mon_a", "topRight");
        map.insert("hotcorner".to_string(), dom);
        let (cnt, _) = summarize_zone_bindings(&map, "mon_a", "topRight");
        assert_eq!(cnt, 0);
    }

    #[test]
    fn monitor_override_payload_and_detected_monitors_parse_cleanly() {
        let mut domains = HashMap::new();
        domains.insert(
            "hotcorner".to_string(),
            json!({
                "detectedMonitors": [
                    { "id": "m1", "displayName": "显示器 1", "index": 1, "isPrimary": true, "width": 2560, "height": 1440 },
                    { "id": "m2", "displayName": "显示器 2", "index": 2, "isPrimary": false, "width": 1920, "height": 1080 }
                ]
            }),
        );
        let mons = parse_detected_monitors(&domains);
        assert_eq!(mons.len(), 2);
        assert!(mons[0].is_primary);
        assert_eq!(mons[1].width, 1920);

        let ov = build_monitor_override_payload("m2", MonitorScopeModeUi::Custom, true);
        assert_eq!(ov["monitorOverride"]["monitorId"], "m2");
        assert_eq!(ov["monitorOverride"]["mode"], "custom");
        assert_eq!(ov["monitorOverride"]["copyFromShared"], true);
    }

    #[test]
    fn shared_boundary_detection_identifies_seams_and_respects_toggle() {
        let left_mon = DetectedMonitorItem {
            id: "DISPLAY1".into(),
            display_name: "显示器 1".into(),
            index: 1,
            is_primary: true,
            left: 0,
            top: 0,
            width: 2560,
            height: 1440,
        };
        let right_mon = DetectedMonitorItem {
            id: "DISPLAY2".into(),
            display_name: "显示器 2".into(),
            index: 2,
            is_primary: false,
            left: 2560,
            top: 0,
            width: 1920,
            height: 1080,
        };
        let both = vec![left_mon.clone(), right_mon.clone()];

        // 左屏右侧与右屏拼接：右边缘与右上角被视为拼缝避让，左/上/下边缘自由
        let mask_l = detect_shared_boundary_zones(&left_mon, &both, true);
        assert!(mask_l.right_edge);
        assert!(mask_l.top_right);
        assert!(!mask_l.left_edge);
        assert!(!mask_l.top_edge);
        assert!(!mask_l.bottom_edge);
        assert!(!mask_l.top_left);

        // 右屏左侧与左屏拼接：左边缘与左上/左下角避让，右侧完全自由
        let mask_r = detect_shared_boundary_zones(&right_mon, &both, true);
        assert!(mask_r.left_edge);
        assert!(mask_r.top_left);
        assert!(mask_r.bottom_left);
        assert!(!mask_r.right_edge);
        assert!(!mask_r.top_right);

        // 关闭 ignoreSharedEdges 时全为 false
        let mask_off = detect_shared_boundary_zones(&left_mon, &both, false);
        assert!(!mask_off.any_blocked());

        // 单屏绝不误报
        let mask_single = detect_shared_boundary_zones(&left_mon, std::slice::from_ref(&left_mon), true);
        assert!(!mask_single.any_blocked());

        // 未提供真实拓扑坐标（双屏均在 0,0 重叠）不误报
        let overlap_b = DetectedMonitorItem { left: 0, top: 0, ..right_mon };
        let overlap_pair = [left_mon.clone(), overlap_b];
        let mask_overlap = detect_shared_boundary_zones(&left_mon, &overlap_pair, true);
        assert!(!mask_overlap.any_blocked());
    }
}
