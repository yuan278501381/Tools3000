//! 8 热区（4 角落 + 4 贴边）× 6 模态 × 多屏负坐标触发角几何引擎与编解码器。
//!
//! 严格对照原 C++ `HotCornerTypes.h` / `HotCornerGeometry.h` / `HotCornerConfigCodec.h` / `HotCornerEngine`：
//! - 完整支持负坐标副屏与混合 DPI 滞回锁定；
//! - 精准屏蔽多显示器拼接处的共享内角与共享内边；
//! - 无焦点微光承接条始终为极小局部包围盒，绝不触发 Windows 专注助手；
//! - `#399/#416` `schemaInitialized` 护栏彻底杜绝旧版默认右上角截图幽灵复活。

use std::collections::HashMap;

use serde::{Deserialize, Serialize};
use serde_json::{Value, json};

use crate::action::{BuiltinCommand, KeyStroke};
use crate::constants::{
    DEFAULT_HOTCORNER_DELAY_MS, HOTCORNER_BUILTIN_PREFIX, HOTCORNER_HOTKEY_PREFIX,
    HOTCORNER_LUA_PREFIX, HOTCORNER_RUN_PREFIX, HOTCORNER_SHELL_PREFIX, MAX_HOTCORNER_DELAY_MS,
    MIN_HOTCORNER_DELAY_MS,
};
use crate::geometry::{ScreenRect, TrackPoint};

/// 8 热区枚举（4 角落 + 4 贴边）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[repr(u8)]
pub enum HotZone {
    #[default]
    None = 0,
    TopLeft = 1,
    TopRight = 2,
    BottomLeft = 3,
    BottomRight = 4,
    TopEdge = 5,
    BottomEdge = 6,
    LeftEdge = 7,
    RightEdge = 8,
}

pub const ALL_HOT_ZONES: [HotZone; 8] = [
    HotZone::TopLeft,
    HotZone::TopRight,
    HotZone::BottomLeft,
    HotZone::BottomRight,
    HotZone::TopEdge,
    HotZone::BottomEdge,
    HotZone::LeftEdge,
    HotZone::RightEdge,
];

impl HotZone {
    pub const fn is_corner(self) -> bool {
        matches!(
            self,
            Self::TopLeft | Self::TopRight | Self::BottomLeft | Self::BottomRight
        )
    }

    pub const fn is_edge(self) -> bool {
        matches!(
            self,
            Self::TopEdge | Self::BottomEdge | Self::LeftEdge | Self::RightEdge
        )
    }

    pub const fn as_key(self) -> &'static str {
        match self {
            Self::TopLeft => "topLeft",
            Self::TopRight => "topRight",
            Self::BottomLeft => "bottomLeft",
            Self::BottomRight => "bottomRight",
            Self::TopEdge => "topEdge",
            Self::BottomEdge => "bottomEdge",
            Self::LeftEdge => "leftEdge",
            Self::RightEdge => "rightEdge",
            Self::None => "none",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "topLeft" => Some(Self::TopLeft),
            "topRight" => Some(Self::TopRight),
            "bottomLeft" => Some(Self::BottomLeft),
            "bottomRight" => Some(Self::BottomRight),
            "topEdge" => Some(Self::TopEdge),
            "bottomEdge" => Some(Self::BottomEdge),
            "leftEdge" => Some(Self::LeftEdge),
            "rightEdge" => Some(Self::RightEdge),
            _ => None,
        }
    }

    const fn array_index(self) -> Option<usize> {
        let raw = self as usize;
        if raw >= 1 && raw <= 8 {
            Some(raw - 1)
        } else {
            None
        }
    }
}

/// 热区 6 种交互模态。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Hash, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
#[repr(u8)]
pub enum HotZoneTrigger {
    #[default]
    Hover = 0,
    LeftClick = 1,
    RightClick = 2,
    MiddleClick = 3,
    WheelUp = 4,
    WheelDown = 5,
}

pub const ALL_HOT_ZONE_TRIGGERS: [HotZoneTrigger; 6] = [
    HotZoneTrigger::Hover,
    HotZoneTrigger::LeftClick,
    HotZoneTrigger::RightClick,
    HotZoneTrigger::MiddleClick,
    HotZoneTrigger::WheelUp,
    HotZoneTrigger::WheelDown,
];

impl HotZoneTrigger {
    pub const fn as_key(self) -> &'static str {
        match self {
            Self::Hover => "hover",
            Self::LeftClick => "leftClick",
            Self::RightClick => "rightClick",
            Self::MiddleClick => "middleClick",
            Self::WheelUp => "wheelUp",
            Self::WheelDown => "wheelDown",
        }
    }

    pub fn from_key(key: &str) -> Option<Self> {
        match key {
            "hover" => Some(Self::Hover),
            "leftClick" => Some(Self::LeftClick),
            "rightClick" => Some(Self::RightClick),
            "middleClick" => Some(Self::MiddleClick),
            "wheelUp" => Some(Self::WheelUp),
            "wheelDown" => Some(Self::WheelDown),
            _ => None,
        }
    }
}

/// 多显示器配置作用域三态。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "snake_case")]
pub enum MonitorScopeMode {
    #[default]
    Inherit,
    Custom,
    Disabled,
}

impl MonitorScopeMode {
    pub fn parse(raw: &str) -> Self {
        match raw.trim().to_ascii_lowercase().as_str() {
            "custom" => Self::Custom,
            "disabled" => Self::Disabled,
            _ => Self::Inherit,
        }
    }

    pub const fn as_str(self) -> &'static str {
        match self {
            Self::Inherit => "inherit",
            Self::Custom => "custom",
            Self::Disabled => "disabled",
        }
    }
}

/// 单槽热区动作配置。
#[derive(Debug, Clone, Default, PartialEq, Eq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct HotCornerConfig {
    pub action: String,
    #[serde(default)]
    pub command_param: String,
}

impl HotCornerConfig {
    pub fn is_empty(&self) -> bool {
        self.action.is_empty()
    }
}

/// 单热区 6 模态槽位集合。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HotZoneSlotSet {
    pub triggers: [HotCornerConfig; 6],
}

impl HotZoneSlotSet {
    pub fn get(&self, t: HotZoneTrigger) -> &HotCornerConfig {
        &self.triggers[t as usize]
    }

    pub fn set(&mut self, t: HotZoneTrigger, cfg: HotCornerConfig) {
        self.triggers[t as usize] = cfg;
    }

    pub fn has_any_action(&self) -> bool {
        self.triggers.iter().any(|c| !c.is_empty())
    }
}

/// 完整 8 热区 × 6 模态配置方案。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct HotZoneProfile {
    pub zones: [HotZoneSlotSet; 8],
}

impl HotZoneProfile {
    pub fn get(&self, z: HotZone, t: HotZoneTrigger) -> Option<&HotCornerConfig> {
        let idx = z.array_index()?;
        Some(self.zones[idx].get(t))
    }

    pub fn set(&mut self, z: HotZone, t: HotZoneTrigger, cfg: HotCornerConfig) {
        if let Some(idx) = z.array_index() {
            self.zones[idx].set(t, cfg);
        }
    }

    pub fn has_any_action(&self) -> bool {
        self.zones.iter().any(HotZoneSlotSet::has_any_action)
    }

    pub fn zone_has_action(&self, z: HotZone) -> bool {
        z.array_index()
            .is_some_and(|idx| self.zones[idx].has_any_action())
    }
}

/// 单块显示器独立覆写。
#[derive(Debug, Clone, Default, PartialEq, Eq)]
pub struct MonitorHotZoneOverride {
    pub mode: MonitorScopeMode,
    pub profile: HotZoneProfile,
}

/// 物理显示器拓扑快照（兼容多屏负坐标与混合 DPI）。
#[derive(Debug, Clone, PartialEq, Serialize, Deserialize)]
#[serde(rename_all = "camelCase")]
pub struct MonitorRectInfo {
    pub id: String,
    pub device_name: String,
    pub display_name: String,
    pub index: i32,
    pub is_primary: bool,
    pub rc_monitor: ScreenRect,
    pub dpi_scale: f64,
}

/// 热区几何参数。
#[derive(Debug, Clone, Copy, PartialEq)]
pub struct HotZoneGeometryParams {
    pub entry_tolerance_px: i32,
    pub corner_active_box_dip: f64,
    pub edge_active_band_dip: f64,
    pub edge_corner_exclude_ratio: f64,
    pub edge_corner_exclude_min_dip: f64,
    pub edge_corner_exclude_max_dip: f64,
    pub corner_indicator_dip: f64,
    pub edge_indicator_thick_dip: f64,
    pub edge_indicator_ratio: f64,
    pub edge_indicator_min_dip: f64,
    pub edge_indicator_max_dip: f64,
}

impl Default for HotZoneGeometryParams {
    fn default() -> Self {
        Self {
            entry_tolerance_px: 2,
            corner_active_box_dip: 16.0,
            edge_active_band_dip: 8.0,
            edge_corner_exclude_ratio: 0.14,
            edge_corner_exclude_min_dip: 48.0,
            edge_corner_exclude_max_dip: 140.0,
            corner_indicator_dip: 14.0,
            edge_indicator_thick_dip: 6.0,
            edge_indicator_ratio: 0.34,
            edge_indicator_min_dip: 120.0,
            edge_indicator_max_dip: 300.0,
        }
    }
}

#[inline]
pub fn scale_hot_zone_dip(dip: f64, dpi_scale: f64) -> i32 {
    let safe = if dpi_scale > 0.25 && dpi_scale < 8.0 {
        dpi_scale
    } else {
        1.0
    };
    ((dip * safe).round() as i32).max(1)
}

/// 查找光标所在物理显示器（完整支持多屏负坐标）。
pub fn find_monitor_for_point(
    monitors: &[MonitorRectInfo],
    pt: TrackPoint,
) -> Option<&MonitorRectInfo> {
    monitors.iter().find(|m| m.rc_monitor.contains(pt))
}

/// 计算单块显示器上某热区的有效激活判定带（进入态紧贴物理外沿，锁定态带防抖滞回带）。
pub fn compute_zone_hit_rect(
    mon: &MonitorRectInfo,
    zone: HotZone,
    already_active: bool,
    params: &HotZoneGeometryParams,
) -> ScreenRect {
    let rc = mon.rc_monitor;
    let w = rc.width();
    let h = rc.height();
    if w <= 8 || h <= 8 || zone == HotZone::None {
        return ScreenRect::default();
    }
    let tol = params.entry_tolerance_px.max(1);
    let corner_band = if already_active {
        scale_hot_zone_dip(params.corner_active_box_dip, mon.dpi_scale).max(tol + 1)
    } else {
        tol + 1
    };
    let edge_band = if already_active {
        scale_hot_zone_dip(params.edge_active_band_dip, mon.dpi_scale).max(tol + 1)
    } else {
        tol + 1
    };

    let min_excl = scale_hot_zone_dip(params.edge_corner_exclude_min_dip, mon.dpi_scale);
    let max_excl = scale_hot_zone_dip(params.edge_corner_exclude_max_dip, mon.dpi_scale);
    let excl_x = ((w as f64 * params.edge_corner_exclude_ratio).round() as i32)
        .clamp(min_excl, max_excl)
        .min(w / 3);
    let excl_y = ((h as f64 * params.edge_corner_exclude_ratio).round() as i32)
        .clamp(min_excl, max_excl)
        .min(h / 3);

    match zone {
        HotZone::TopLeft => ScreenRect::new(rc.left, rc.top, rc.left + corner_band, rc.top + corner_band),
        HotZone::TopRight => ScreenRect::new(rc.right - corner_band, rc.top, rc.right, rc.top + corner_band),
        HotZone::BottomLeft => ScreenRect::new(rc.left, rc.bottom - corner_band, rc.left + corner_band, rc.bottom),
        HotZone::BottomRight => ScreenRect::new(rc.right - corner_band, rc.bottom - corner_band, rc.right, rc.bottom),
        HotZone::TopEdge => ScreenRect::new(rc.left + excl_x, rc.top, rc.right - excl_x, rc.top + edge_band),
        HotZone::BottomEdge => ScreenRect::new(rc.left + excl_x, rc.bottom - edge_band, rc.right - excl_x, rc.bottom),
        HotZone::LeftEdge => ScreenRect::new(rc.left, rc.top + excl_y, rc.left + edge_band, rc.bottom - excl_y),
        HotZone::RightEdge => ScreenRect::new(rc.right - edge_band, rc.top + excl_y, rc.right, rc.bottom - excl_y),
        HotZone::None => ScreenRect::default(),
    }
}

/// 判定光标在单块显示器上的命中热区（支持滞回锁定，角落优先级高于贴边）。
pub fn detect_hot_zone_in_monitor(
    pt: TrackPoint,
    mon: &MonitorRectInfo,
    current_active_zone: HotZone,
    params: &HotZoneGeometryParams,
) -> HotZone {
    if !mon.rc_monitor.contains(pt) {
        return HotZone::None;
    }
    if current_active_zone != HotZone::None {
        let active_rc = compute_zone_hit_rect(mon, current_active_zone, true, params);
        if active_rc.contains(pt) {
            if current_active_zone.is_edge() {
                for corner in [
                    HotZone::TopLeft,
                    HotZone::TopRight,
                    HotZone::BottomLeft,
                    HotZone::BottomRight,
                ] {
                    if compute_zone_hit_rect(mon, corner, false, params).contains(pt) {
                        return corner;
                    }
                }
            }
            return current_active_zone;
        }
    }
    for zone in ALL_HOT_ZONES {
        if compute_zone_hit_rect(mon, zone, false, params).contains(pt) {
            return zone;
        }
    }
    HotZone::None
}

/// 检测指定热区点是否位于多显示器拼接共享边界上（共享内角 + 共享内边防误触屏蔽）。
pub fn is_shared_monitor_boundary(
    pt: TrackPoint,
    zone: HotZone,
    current_mon: &MonitorRectInfo,
    all_monitors: &[MonitorRectInfo],
) -> bool {
    if zone == HotZone::None || all_monitors.len() <= 1 {
        return false;
    }
    const OFF: i32 = 4;
    let rc = current_mon.rc_monitor;
    let probes: Vec<TrackPoint> = match zone {
        HotZone::TopLeft => vec![
            TrackPoint::new(rc.left - OFF, rc.top + 1),
            TrackPoint::new(rc.left + 1, rc.top - OFF),
            TrackPoint::new(rc.left - OFF, rc.top - OFF),
        ],
        HotZone::TopRight => vec![
            TrackPoint::new(rc.right + OFF - 1, rc.top + 1),
            TrackPoint::new(rc.right - 2, rc.top - OFF),
            TrackPoint::new(rc.right + OFF - 1, rc.top - OFF),
        ],
        HotZone::BottomLeft => vec![
            TrackPoint::new(rc.left - OFF, rc.bottom - 2),
            TrackPoint::new(rc.left + 1, rc.bottom + OFF - 1),
            TrackPoint::new(rc.left - OFF, rc.bottom + OFF - 1),
        ],
        HotZone::BottomRight => vec![
            TrackPoint::new(rc.right + OFF - 1, rc.bottom - 2),
            TrackPoint::new(rc.right - 2, rc.bottom + OFF - 1),
            TrackPoint::new(rc.right + OFF - 1, rc.bottom + OFF - 1),
        ],
        HotZone::TopEdge => vec![TrackPoint::new(pt.x, rc.top - OFF)],
        HotZone::BottomEdge => vec![TrackPoint::new(pt.x, rc.bottom + OFF - 1)],
        HotZone::LeftEdge => vec![TrackPoint::new(rc.left - OFF, pt.y)],
        HotZone::RightEdge => vec![TrackPoint::new(rc.right + OFF - 1, pt.y)],
        HotZone::None => return false,
    };

    for probe in probes {
        for other in all_monitors {
            if other.id == current_mon.id && other.rc_monitor == current_mon.rc_monitor {
                continue;
            }
            if other.rc_monitor.contains(probe) {
                return true;
            }
        }
    }
    false
}

/// 计算极小局部微光提示条包围盒 RECT（严禁全屏，天然避让专注助手）。
pub fn compute_zone_indicator_rect(
    mon: &MonitorRectInfo,
    zone: HotZone,
    params: &HotZoneGeometryParams,
) -> ScreenRect {
    let rc = mon.rc_monitor;
    let w = rc.width();
    let h = rc.height();
    if w <= 16 || h <= 16 || zone == HotZone::None {
        return ScreenRect::default();
    }
    let corner_sz = scale_hot_zone_dip(params.corner_indicator_dip, mon.dpi_scale);
    let thick = scale_hot_zone_dip(params.edge_indicator_thick_dip, mon.dpi_scale);
    let min_len = scale_hot_zone_dip(params.edge_indicator_min_dip, mon.dpi_scale);
    let max_len = scale_hot_zone_dip(params.edge_indicator_max_dip, mon.dpi_scale);
    let h_len = ((w as f64 * params.edge_indicator_ratio).round() as i32)
        .clamp(min_len, max_len)
        .min(w / 2);
    let v_len = ((h as f64 * params.edge_indicator_ratio).round() as i32)
        .clamp(min_len, max_len)
        .min(h / 2);

    match zone {
        HotZone::TopLeft => ScreenRect::new(rc.left, rc.top, rc.left + corner_sz, rc.top + corner_sz),
        HotZone::TopRight => ScreenRect::new(rc.right - corner_sz, rc.top, rc.right, rc.top + corner_sz),
        HotZone::BottomLeft => ScreenRect::new(rc.left, rc.bottom - corner_sz, rc.left + corner_sz, rc.bottom),
        HotZone::BottomRight => ScreenRect::new(rc.right - corner_sz, rc.bottom - corner_sz, rc.right, rc.bottom),
        HotZone::TopEdge => {
            let cx = rc.left + w / 2;
            ScreenRect::new(cx - h_len / 2, rc.top, cx + h_len / 2, rc.top + thick)
        }
        HotZone::BottomEdge => {
            let cx = rc.left + w / 2;
            ScreenRect::new(cx - h_len / 2, rc.bottom - thick, cx + h_len / 2, rc.bottom)
        }
        HotZone::LeftEdge => {
            let cy = rc.top + h / 2;
            ScreenRect::new(rc.left, cy - v_len / 2, rc.left + thick, cy + v_len / 2)
        }
        HotZone::RightEdge => {
            let cy = rc.top + h / 2;
            ScreenRect::new(rc.right - thick, cy - v_len / 2, rc.right, cy + v_len / 2)
        }
        HotZone::None => ScreenRect::default(),
    }
}

/// 多显示器三态路由解析（Disabled -> None, Custom -> 自定义方案, Inherit -> 共享方案）。
pub fn resolve_effective_hot_zone_profile<'a>(
    shared: &'a HotZoneProfile,
    overrides: &'a HashMap<String, MonitorHotZoneOverride>,
    monitor_id: &str,
) -> Option<&'a HotZoneProfile> {
    if let Some(ov) = overrides.get(monitor_id) {
        return match ov.mode {
            MonitorScopeMode::Disabled => None,
            MonitorScopeMode::Custom => Some(&ov.profile),
            MonitorScopeMode::Inherit => Some(shared),
        };
    }
    Some(shared)
}

/// 触发角引擎完整配置与状态机。
#[derive(Debug, Clone)]
pub struct HotCornerState {
    pub enabled: bool,
    pub auto_bypass_fullscreen: bool,
    pub trigger_delay_ms: i32,
    pub show_zone_indicator: bool,
    pub ignore_shared_edges: bool,
    pub shared: HotZoneProfile,
    pub monitors: HashMap<String, MonitorHotZoneOverride>,
    pub active_zone: HotZone,
    pub active_monitor_id: String,
    pub entered_at_ms: u64,
    pub hover_fired_for_entry: bool,
}

impl Default for HotCornerState {
    fn default() -> Self {
        Self {
            enabled: false,
            auto_bypass_fullscreen: true,
            trigger_delay_ms: DEFAULT_HOTCORNER_DELAY_MS,
            show_zone_indicator: true,
            ignore_shared_edges: true,
            shared: HotZoneProfile::default(),
            monitors: HashMap::new(),
            active_zone: HotZone::None,
            active_monitor_id: String::new(),
            entered_at_ms: 0,
            hover_fired_for_entry: false,
        }
    }
}

impl HotCornerState {
    /// 更新光标位置并评估是否到达悬停触发时刻（兼容负坐标多屏、共享边屏蔽与全屏避让）。
    pub fn on_pointer_tick(
        &mut self,
        pt: TrackPoint,
        now_ms: u64,
        monitors: &[MonitorRectInfo],
        fullscreen_active: bool,
        params: &HotZoneGeometryParams,
    ) -> Option<HotCornerConfig> {
        if !self.enabled || (self.auto_bypass_fullscreen && fullscreen_active) {
            self.active_zone = HotZone::None;
            self.hover_fired_for_entry = false;
            return None;
        }
        let Some(mon) = find_monitor_for_point(monitors, pt) else {
            self.active_zone = HotZone::None;
            self.hover_fired_for_entry = false;
            return None;
        };
        let cur_zone = if self.active_monitor_id == mon.id {
            self.active_zone
        } else {
            HotZone::None
        };
        let detected = detect_hot_zone_in_monitor(pt, mon, cur_zone, params);
        if detected == HotZone::None {
            self.active_zone = HotZone::None;
            self.active_monitor_id.clear();
            self.hover_fired_for_entry = false;
            return None;
        }
        if self.ignore_shared_edges && is_shared_monitor_boundary(pt, detected, mon, monitors) {
            self.active_zone = HotZone::None;
            self.hover_fired_for_entry = false;
            return None;
        }

        if detected != self.active_zone || mon.id != self.active_monitor_id {
            self.active_zone = detected;
            self.active_monitor_id = mon.id.clone();
            self.entered_at_ms = now_ms;
            self.hover_fired_for_entry = false;
            return None;
        }

        if !self.hover_fired_for_entry
            && now_ms.saturating_sub(self.entered_at_ms)
                >= self.trigger_delay_ms.clamp(MIN_HOTCORNER_DELAY_MS, MAX_HOTCORNER_DELAY_MS) as u64
        {
            let prof = resolve_effective_hot_zone_profile(&self.shared, &self.monitors, &mon.id)?;
            let cfg = prof.get(detected, HotZoneTrigger::Hover)?;
            if !cfg.is_empty() {
                self.hover_fired_for_entry = true;
                return Some(cfg.clone());
            }
        }
        None
    }

    /// JSON 编解码：支持旧版 4 角与新版 8 热区，同时守护 `#399/#416` `schemaInitialized` 防止幽灵复活。
    pub fn load_from_json(&mut self, section: &Value) {
        let Some(obj) = section.as_object() else {
            return;
        };
        self.shared = HotZoneProfile::default();
        self.monitors.clear();
        if let Some(v) = obj.get("enabled").and_then(Value::as_bool) {
            self.enabled = v;
        }
        if let Some(v) = obj.get("autoBypassFullscreen").and_then(Value::as_bool) {
            self.auto_bypass_fullscreen = v;
        }
        if let Some(v) = obj
            .get("triggerDelay")
            .or_else(|| obj.get("delay"))
            .and_then(Value::as_i64)
        {
            self.trigger_delay_ms =
                (v as i32).clamp(MIN_HOTCORNER_DELAY_MS, MAX_HOTCORNER_DELAY_MS);
        }
        if let Some(v) = obj.get("showZoneIndicator").and_then(Value::as_bool) {
            self.show_zone_indicator = v;
        }
        if let Some(v) = obj.get("ignoreSharedEdges").and_then(Value::as_bool) {
            self.ignore_shared_edges = v;
        }

        let schema_initialized = obj
            .get("schemaInitialized")
            .and_then(Value::as_bool)
            .unwrap_or(false);
        let has_shared = obj.get("shared").is_some_and(Value::is_object);
        let has_monitors = obj.get("monitors").is_some_and(Value::is_object);
        let allow_legacy_default_fallback = !schema_initialized && !has_shared && !has_monitors;

        if let Some(shared_obj) = obj.get("shared").and_then(Value::as_object) {
            self.shared = decode_profile_json(shared_obj);
        } else {
            let legacy = [
                ("topLeft", HotZone::TopLeft, ""),
                ("topRight", HotZone::TopRight, "capture"),
                ("bottomLeft", HotZone::BottomLeft, ""),
                ("bottomRight", HotZone::BottomRight, "search"),
            ];
            for (key, zone, def_act) in legacy {
                if let Some(val) = obj.get(key) {
                    if let Some(mut cfg) = parse_hotcorner_action_json(val) {
                        if let Some(p) = obj
                            .get(&format!("{key}Param"))
                            .and_then(Value::as_str)
                            .map(str::trim)
                            .filter(|s| !s.is_empty())
                        {
                            cfg.command_param = p.to_string();
                        }
                        self.shared.set(zone, HotZoneTrigger::Hover, cfg);
                    }
                } else if allow_legacy_default_fallback && !def_act.is_empty() {
                    self.shared.set(
                        zone,
                        HotZoneTrigger::Hover,
                        HotCornerConfig {
                            action: def_act.to_string(),
                            command_param: String::new(),
                        },
                    );
                }
            }
        }

        if let Some(mon_obj) = obj.get("monitors").and_then(Value::as_object) {
            for (mon_id, mon_val) in mon_obj {
                let Some(m_obj) = mon_val.as_object() else {
                    continue;
                };
                let mode = MonitorScopeMode::parse(
                    m_obj.get("mode").and_then(Value::as_str).unwrap_or("inherit"),
                );
                let profile = m_obj
                    .get("zones")
                    .and_then(Value::as_object)
                    .map(decode_profile_json)
                    .unwrap_or_default();
                if mode != MonitorScopeMode::Inherit || profile.has_any_action() {
                    self.monitors.insert(
                        mon_id.clone(),
                        MonitorHotZoneOverride { mode, profile },
                    );
                }
            }
        }
    }

    pub fn to_settings_json(&self) -> Value {
        let mut shared_map = serde_json::Map::new();
        for z in ALL_HOT_ZONES {
            let mut z_map = serde_json::Map::new();
            for t in ALL_HOT_ZONE_TRIGGERS {
                let cfg = self.shared.get(z, t).cloned().unwrap_or_default();
                z_map.insert(t.as_key().to_string(), hotcorner_action_to_json(&cfg));
            }
            shared_map.insert(z.as_key().to_string(), Value::Object(z_map));
        }

        let mut monitors_map = serde_json::Map::new();
        for (mon_id, ov) in &self.monitors {
            let mut z_root = serde_json::Map::new();
            for z in ALL_HOT_ZONES {
                let mut z_map = serde_json::Map::new();
                for t in ALL_HOT_ZONE_TRIGGERS {
                    let cfg = ov.profile.get(z, t).cloned().unwrap_or_default();
                    z_map.insert(t.as_key().to_string(), hotcorner_action_to_json(&cfg));
                }
                z_root.insert(z.as_key().to_string(), Value::Object(z_map));
            }
            monitors_map.insert(
                mon_id.clone(),
                json!({
                    "mode": ov.mode.as_str(),
                    "zones": Value::Object(z_root),
                }),
            );
        }

        json!({
            "schemaInitialized": true,
            "enabled": self.enabled,
            "autoBypassFullscreen": self.auto_bypass_fullscreen,
            "delay": self.trigger_delay_ms,
            "showZoneIndicator": self.show_zone_indicator,
            "ignoreSharedEdges": self.ignore_shared_edges,
            "shared": Value::Object(shared_map),
            "monitors": Value::Object(monitors_map),
        })
    }
}

fn decode_profile_json(obj: &serde_json::Map<String, Value>) -> HotZoneProfile {
    let mut prof = HotZoneProfile::default();
    for (zk, zv) in obj {
        let Some(zone) = HotZone::from_key(zk) else {
            continue;
        };
        let Some(z_obj) = zv.as_object() else {
            continue;
        };
        for (tk, tv) in z_obj {
            let Some(trig) = HotZoneTrigger::from_key(tk) else {
                continue;
            };
            if let Some(cfg) = parse_hotcorner_action_json(tv) {
                prof.set(zone, trig, cfg);
            }
        }
    }
    prof
}

/// 将单槽触发角动作编码为标准 JSON。
pub fn hotcorner_action_to_json(cfg: &HotCornerConfig) -> Value {
    let raw = cfg.action.as_str();
    if raw.is_empty() {
        return json!({ "actionType": "none", "commandIndex": -1, "keyStroke": "", "commandParam": "", "raw": "" });
    }
    if let Some(ks) = raw.strip_prefix(HOTCORNER_HOTKEY_PREFIX) {
        return json!({ "actionType": "hotkey", "commandIndex": -1, "keyStroke": ks, "commandParam": "", "raw": raw });
    }
    if let Some(prog) = raw.strip_prefix(HOTCORNER_RUN_PREFIX) {
        return json!({ "actionType": "run", "programPath": prog, "commandParam": cfg.command_param, "raw": raw });
    }
    if let Some(cmd) = raw.strip_prefix(HOTCORNER_SHELL_PREFIX) {
        return json!({ "actionType": "shell", "shellCommand": cmd, "commandParam": cfg.command_param, "raw": raw });
    }
    if let Some(script) = raw.strip_prefix(HOTCORNER_LUA_PREFIX) {
        return json!({ "actionType": "lua", "luaScript": script, "commandParam": cfg.command_param, "raw": raw });
    }
    let stripped = raw.strip_prefix(HOTCORNER_BUILTIN_PREFIX).unwrap_or(raw);
    if let Some(cmd) = BuiltinCommand::parse_str(stripped) {
        return json!({
            "actionType": "builtin",
            "commandIndex": cmd as i32,
            "keyStroke": "",
            "commandParam": cfg.command_param,
            "raw": raw,
        });
    }
    json!({ "actionType": "none", "commandIndex": -1, "keyStroke": "", "commandParam": "", "raw": "" })
}

/// 解析字符串/整数/对象形态的触发角槽位动作。
pub fn parse_hotcorner_action_json(value: &Value) -> Option<HotCornerConfig> {
    if let Some(text) = value.as_str() {
        let trimmed = text.trim();
        if trimmed.is_empty() {
            return Some(HotCornerConfig::default());
        }
        if let Some(ks_raw) = trimmed.strip_prefix(HOTCORNER_HOTKEY_PREFIX) {
            let ks = KeyStroke::parse_str(ks_raw);
            if ks.virtual_key == 0 && !ks_raw.trim().is_empty() {
                return None;
            }
            return Some(HotCornerConfig {
                action: format!("{HOTCORNER_HOTKEY_PREFIX}{}", ks.to_display_string()),
                command_param: String::new(),
            });
        }
        if trimmed.starts_with(HOTCORNER_RUN_PREFIX)
            || trimmed.starts_with(HOTCORNER_SHELL_PREFIX)
            || trimmed.starts_with(HOTCORNER_LUA_PREFIX)
        {
            return Some(HotCornerConfig {
                action: trimmed.to_string(),
                command_param: String::new(),
            });
        }
        let stripped = trimmed
            .strip_prefix(HOTCORNER_BUILTIN_PREFIX)
            .unwrap_or(trimmed);
        if let Some(cmd) = BuiltinCommand::parse_str(stripped) {
            return Some(HotCornerConfig {
                action: (cmd as i32).to_string(),
                command_param: String::new(),
            });
        }
        return None;
    }
    if let Some(idx) = value.as_i64() {
        let idx = idx as i32;
        if idx == -1 {
            return Some(HotCornerConfig::default());
        }
        BuiltinCommand::from_index(idx)?;
        return Some(HotCornerConfig {
            action: idx.to_string(),
            command_param: String::new(),
        });
    }
    if let Some(obj) = value.as_object() {
        let action_type = obj.get("actionType").and_then(Value::as_str).unwrap_or("");
        match action_type {
            "none" => return Some(HotCornerConfig::default()),
            "hotkey" => {
                let raw_ks = obj.get("keyStroke").and_then(Value::as_str).unwrap_or("");
                let ks = KeyStroke::parse_str(raw_ks);
                return Some(HotCornerConfig {
                    action: format!("{HOTCORNER_HOTKEY_PREFIX}{}", ks.to_display_string()),
                    command_param: String::new(),
                });
            }
            "builtin" => {
                let idx = obj.get("commandIndex").and_then(Value::as_i64)? as i32;
                if idx == -1 {
                    return Some(HotCornerConfig::default());
                }
                BuiltinCommand::from_index(idx)?;
                return Some(HotCornerConfig {
                    action: idx.to_string(),
                    command_param: obj
                        .get("commandParam")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                });
            }
            _ => {
                if let Some(raw_act) = obj.get("action").and_then(Value::as_str) {
                    let mut cfg = parse_hotcorner_action_json(&Value::String(raw_act.to_string()))?;
                    if let Some(p) = obj.get("commandParam").and_then(Value::as_str) {
                        cfg.command_param = p.trim().to_string();
                    }
                    return Some(cfg);
                }
            }
        }
    }
    None
}
