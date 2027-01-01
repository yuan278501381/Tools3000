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

/// 悬停触发后防连发默认冷却时长（毫秒，1:1 对齐 `HotCornerEngine.cpp:604`）。
pub const DEFAULT_HOTCORNER_COOLDOWN_MS: u64 = 1_000;
/// 多屏相邻共享边静止确认最小门控时长（毫秒，1:1 对齐 `HotCornerEngine.cpp:762`）。
pub const SHARED_BOUNDARY_MIN_DELAY_MS: u64 = 350;

/// 单次指针巡检输入上下文（支持左/右键拖拽阻断与浮层/手势互斥）。
#[derive(Debug, Clone, Copy, Default, PartialEq, Eq)]
pub struct HotCornerTickInput {
    pub pt: TrackPoint,
    pub now_ms: u64,
    pub fullscreen_active: bool,
    pub pointer_buttons_down: bool,
    pub overlay_or_gesture_blocking: bool,
}

/// 单次指针巡检状态机输出（供驱动微光指示条、动态读条进度与 150ms 脉冲反馈）。
#[derive(Debug, Clone, Default, PartialEq)]
pub struct HotCornerTickOutcome {
    pub triggered: Option<HotCornerConfig>,
    pub active_zone: HotZone,
    pub active_monitor_id: String,
    pub dwell_progress: f32,
    pub should_show_indicator: bool,
    pub zone_changed: bool,
    pub pulsed: bool,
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
    pub hover_cooldown_ms: u64,
    pub last_hover_trigger_ms: Option<u64>,
    pub shared_boundary_min_delay_ms: u64,
    pub active_is_shared_boundary: bool,
    pub anchor_pt: Option<TrackPoint>,
    pub last_pt: Option<TrackPoint>,
    pub dwell_progress: f32,
    pub pending_shared_zone: HotZone,
    pub pending_shared_monitor_id: String,
    pub pending_shared_since_ms: u64,
    pub pending_shared_anchor: Option<TrackPoint>,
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
            hover_cooldown_ms: DEFAULT_HOTCORNER_COOLDOWN_MS,
            last_hover_trigger_ms: None,
            shared_boundary_min_delay_ms: SHARED_BOUNDARY_MIN_DELAY_MS,
            active_is_shared_boundary: false,
            anchor_pt: None,
            last_pt: None,
            dwell_progress: 0.0,
            pending_shared_zone: HotZone::None,
            pending_shared_monitor_id: String::new(),
            pending_shared_since_ms: 0,
            pending_shared_anchor: None,
        }
    }
}

impl HotCornerState {
    /// 校验目标显示器上的指定热区是否至少绑定了一项有效触发动作（6 模态任一非空）。
    pub fn has_effective_zone_action(&self, monitor_id: &str, zone: HotZone) -> bool {
        if zone == HotZone::None {
            return false;
        }
        resolve_effective_hot_zone_profile(&self.shared, &self.monitors, monitor_id)
            .is_some_and(|prof| prof.zone_has_action(zone))
    }

    /// 重置当前悬停读条计时（例如鼠标左/右键按下拖拽期间调用，防拖文件到角落误触）。
    pub fn reset_hover_dwell(&mut self, pt: TrackPoint, now_ms: u64) {
        self.entered_at_ms = now_ms;
        self.anchor_pt = Some(pt);
        self.last_pt = Some(pt);
        self.dwell_progress = 0.0;
    }

    fn clear_pending_shared(&mut self) {
        self.pending_shared_zone = HotZone::None;
        self.pending_shared_monitor_id.clear();
        self.pending_shared_since_ms = 0;
        self.pending_shared_anchor = None;
    }

    fn clear_active_zone(&mut self) {
        self.active_zone = HotZone::None;
        self.active_monitor_id.clear();
        self.hover_fired_for_entry = false;
        self.active_is_shared_boundary = false;
        self.anchor_pt = None;
        self.last_pt = None;
        self.dwell_progress = 0.0;
        self.clear_pending_shared();
    }

    fn build_outcome(&self, prev_zone: HotZone, prev_mon: &str) -> HotCornerTickOutcome {
        HotCornerTickOutcome {
            triggered: None,
            active_zone: self.active_zone,
            active_monitor_id: self.active_monitor_id.clone(),
            dwell_progress: self.dwell_progress,
            should_show_indicator: self.show_zone_indicator && self.active_zone != HotZone::None,
            zone_changed: self.active_zone != prev_zone || self.active_monitor_id != prev_mon,
            pulsed: false,
        }
    }

    /// 完整悬停状态机评估（1:1 对齐 `main:src/gesture/HotCornerEngine.cpp:685-775`）：
    /// 1. 空热区过滤：目标热区无任何绑定动作时不亮微光条也不触发；
    /// 2. 1000ms 触发冷却防连发；
    /// 3. 左/右键按下拖拽期间重置悬停计时防拖文件误触；
    /// 4. 多屏相邻共享边 `>= 350ms` 静止确认门控（光标跨屏路过共享边不误亮）。
    pub fn on_pointer_tick_with_input(
        &mut self,
        input: HotCornerTickInput,
        monitors: &[MonitorRectInfo],
        params: &HotZoneGeometryParams,
    ) -> HotCornerTickOutcome {
        let prev_zone = self.active_zone;
        let prev_mon = self.active_monitor_id.clone();

        if !self.enabled
            || (self.auto_bypass_fullscreen && input.fullscreen_active)
            || input.overlay_or_gesture_blocking
        {
            self.clear_active_zone();
            return self.build_outcome(prev_zone, &prev_mon);
        }

        let Some(mon) = find_monitor_for_point(monitors, input.pt) else {
            self.clear_active_zone();
            return self.build_outcome(prev_zone, &prev_mon);
        };

        let prev_hint = if self.active_monitor_id == mon.id && self.active_zone != HotZone::None {
            self.active_zone
        } else if self.pending_shared_monitor_id == mon.id
            && self.pending_shared_zone != HotZone::None
        {
            self.pending_shared_zone
        } else {
            HotZone::None
        };

        let detected = detect_hot_zone_in_monitor(input.pt, mon, prev_hint, params);
        if detected == HotZone::None {
            self.clear_active_zone();
            return self.build_outcome(prev_zone, &prev_mon);
        }

        let is_shared = is_shared_monitor_boundary(input.pt, detected, mon, monitors);
        if self.ignore_shared_edges && is_shared {
            self.clear_active_zone();
            return self.build_outcome(prev_zone, &prev_mon);
        }

        // 1. 空热区过滤：无任何有效绑定动作时不亮指示条也不触发
        let Some(prof) = resolve_effective_hot_zone_profile(&self.shared, &self.monitors, &mon.id)
        else {
            self.clear_active_zone();
            return self.build_outcome(prev_zone, &prev_mon);
        };
        if !prof.zone_has_action(detected) {
            self.clear_active_zone();
            return self.build_outcome(prev_zone, &prev_mon);
        }
        let hover_cfg = prof.get(detected, HotZoneTrigger::Hover).cloned();

        // 2. 多屏相邻共享边 >= 350ms 静止确认门控（光标跨屏路过共享边绝不误亮指示条）
        let already_active_same =
            self.active_zone == detected && self.active_monitor_id == mon.id;
        if is_shared {
            if !already_active_same {
                // 清掉可能来自其他热区的旧活跃态
                if self.active_zone != HotZone::None {
                    self.active_zone = HotZone::None;
                    self.active_monitor_id.clear();
                    self.hover_fired_for_entry = false;
                    self.active_is_shared_boundary = false;
                    self.dwell_progress = 0.0;
                }
                if input.pointer_buttons_down {
                    self.clear_pending_shared();
                    self.last_pt = Some(input.pt);
                    return self.build_outcome(prev_zone, &prev_mon);
                }
                let same_pending = self.pending_shared_zone == detected
                    && self.pending_shared_monitor_id == mon.id;
                let moved = !same_pending
                    || self.last_pt.is_some_and(|lp| lp != input.pt)
                    || self.pending_shared_anchor.is_some_and(|ap| {
                        (input.pt.x - ap.x).abs() > 1 || (input.pt.y - ap.y).abs() > 1
                    });
                if moved {
                    self.pending_shared_zone = detected;
                    self.pending_shared_monitor_id = mon.id.clone();
                    self.pending_shared_since_ms = input.now_ms;
                    self.pending_shared_anchor = Some(input.pt);
                    self.last_pt = Some(input.pt);
                    return self.build_outcome(prev_zone, &prev_mon);
                }
                self.last_pt = Some(input.pt);
                let still_ms = input.now_ms.saturating_sub(self.pending_shared_since_ms);
                if still_ms < self.shared_boundary_min_delay_ms {
                    return self.build_outcome(prev_zone, &prev_mon);
                }
                // 静止满足 >= 350ms 门控，正式激活该共享边热区并保留起始静止时刻
                self.active_zone = detected;
                self.active_monitor_id = mon.id.clone();
                self.entered_at_ms = self.pending_shared_since_ms;
                self.anchor_pt = self.pending_shared_anchor.or(Some(input.pt));
                self.active_is_shared_boundary = true;
                self.hover_fired_for_entry = false;
                self.clear_pending_shared();
            } else {
                // 已激活共享边后，若发生移动则按 HotCornerEngine.cpp:750-758 重置悬停计时
                if input.pointer_buttons_down {
                    self.reset_hover_dwell(input.pt, input.now_ms);
                    return self.build_outcome(prev_zone, &prev_mon);
                }
                let moved = self.last_pt.is_some_and(|lp| lp != input.pt)
                    || self.anchor_pt.is_some_and(|ap| {
                        (input.pt.x - ap.x).abs() > 1 || (input.pt.y - ap.y).abs() > 1
                    });
                if moved {
                    self.reset_hover_dwell(input.pt, input.now_ms);
                    return self.build_outcome(prev_zone, &prev_mon);
                }
            }
        } else {
            self.clear_pending_shared();
            if !already_active_same {
                self.active_zone = detected;
                self.active_monitor_id = mon.id.clone();
                self.entered_at_ms = input.now_ms;
                self.anchor_pt = Some(input.pt);
                self.last_pt = Some(input.pt);
                self.active_is_shared_boundary = false;
                self.hover_fired_for_entry = false;
                self.dwell_progress = 0.0;
                return self.build_outcome(prev_zone, &prev_mon);
            }
        }

        // 3. 鼠标左/右键按下拖拽期间重置悬停计时防拖文件误触
        if input.pointer_buttons_down {
            self.reset_hover_dwell(input.pt, input.now_ms);
            return self.build_outcome(prev_zone, &prev_mon);
        }

        self.last_pt = Some(input.pt);

        let Some(hover) = hover_cfg.filter(|c| !c.is_empty()) else {
            self.dwell_progress = 0.0;
            return self.build_outcome(prev_zone, &prev_mon);
        };
        if self.hover_fired_for_entry {
            self.dwell_progress = 1.0;
            return self.build_outcome(prev_zone, &prev_mon);
        }

        let base_delay_ms = self
            .trigger_delay_ms
            .clamp(MIN_HOTCORNER_DELAY_MS, MAX_HOTCORNER_DELAY_MS) as u64;
        let required_delay_ms = if is_shared {
            base_delay_ms.max(self.shared_boundary_min_delay_ms)
        } else {
            base_delay_ms
        };
        let elapsed_ms = input.now_ms.saturating_sub(self.entered_at_ms);
        self.dwell_progress = if required_delay_ms > 0 {
            (elapsed_ms as f32 / required_delay_ms as f32).clamp(0.0, 1.0)
        } else {
            1.0
        };

        // 4. 触发后 1000ms 冷却防连发
        let cooldown_ready = self.last_hover_trigger_ms.is_none_or(|last| {
            input.now_ms.saturating_sub(last) >= self.hover_cooldown_ms
        });
        let mut outcome = self.build_outcome(prev_zone, &prev_mon);
        if elapsed_ms >= required_delay_ms && cooldown_ready {
            self.hover_fired_for_entry = true;
            self.last_hover_trigger_ms = Some(input.now_ms);
            self.dwell_progress = 1.0;
            outcome.dwell_progress = 1.0;
            outcome.triggered = Some(hover);
            outcome.pulsed = true;
        }
        outcome
    }

    /// 更新光标位置并评估是否到达悬停触发时刻（兼容原签名，内置空热区过滤、1000ms 冷却与 350ms 共享边门控）。
    pub fn on_pointer_tick(
        &mut self,
        pt: TrackPoint,
        now_ms: u64,
        monitors: &[MonitorRectInfo],
        fullscreen_active: bool,
        params: &HotZoneGeometryParams,
    ) -> Option<HotCornerConfig> {
        self.on_pointer_tick_with_input(
            HotCornerTickInput {
                pt,
                now_ms,
                fullscreen_active,
                pointer_buttons_down: false,
                overlay_or_gesture_blocking: false,
            },
            monitors,
            params,
        )
        .triggered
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

    /// RFC 7396 增量热更新：仅修补标量参数或指定的 `zoneUpdate` / `zoneBatchUpdate` /
    /// `clearZone` / `monitorOverride` / `shared` 子树，绝不擦除未触及的现有热区与多屏配置。
    pub fn apply_patch_json(&mut self, patch: &Value) {
        let Some(obj) = patch.as_object() else {
            return;
        };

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

        // 1. 单槽增量更新 `zoneUpdate`
        if let Some(zu) = obj.get("zoneUpdate").and_then(Value::as_object)
            && let Some(zone) = zu.get("zone").and_then(Value::as_str).and_then(HotZone::from_key)
        {
            let trig = zu
                .get("trigger")
                .and_then(Value::as_str)
                .and_then(HotZoneTrigger::from_key)
                .unwrap_or(HotZoneTrigger::Hover);
            let cfg = if zu.get("actionType").is_some()
                || zu.get("commandIndex").is_some()
                || zu.get("keyStroke").is_some()
                || zu.get("programPath").is_some()
                || zu.get("shellCommand").is_some()
                || zu.get("luaScript").is_some()
            {
                parse_hotcorner_action_json(&Value::Object(zu.clone())).unwrap_or_default()
            } else if let Some(act_val) = zu.get("action") {
                let mut parsed = parse_hotcorner_action_json(act_val).unwrap_or_default();
                if let Some(p) = zu.get("commandParam").and_then(Value::as_str) {
                    parsed.command_param = p.trim().to_string();
                }
                parsed
            } else {
                HotCornerConfig::default()
            };
            let target_mon = zu
                .get("monitorId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("shared"));
            if let Some(mid) = target_mon {
                let ov = self.monitors.entry(mid.to_string()).or_insert_with(|| {
                    MonitorHotZoneOverride {
                        mode: MonitorScopeMode::Custom,
                        profile: HotZoneProfile::default(),
                    }
                });
                if ov.mode == MonitorScopeMode::Inherit {
                    ov.mode = MonitorScopeMode::Custom;
                }
                ov.profile.set(zone, trig, cfg);
            } else {
                self.shared.set(zone, trig, cfg);
            }
        }

        // 2. 单热区 6 模态批量增量更新 `zoneBatchUpdate`
        if let Some(zb) = obj.get("zoneBatchUpdate").and_then(Value::as_object)
            && let Some(zone) = zb.get("zone").and_then(Value::as_str).and_then(HotZone::from_key)
            && let Some(trigs_obj) = zb.get("triggers").and_then(Value::as_object)
        {
            let target_mon = zb
                .get("monitorId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("shared"));
            let prof = if let Some(mid) = target_mon {
                let ov = self.monitors.entry(mid.to_string()).or_insert_with(|| {
                    MonitorHotZoneOverride {
                        mode: MonitorScopeMode::Custom,
                        profile: HotZoneProfile::default(),
                    }
                });
                if ov.mode == MonitorScopeMode::Inherit {
                    ov.mode = MonitorScopeMode::Custom;
                }
                &mut ov.profile
            } else {
                &mut self.shared
            };
            for (tk, tv) in trigs_obj {
                let Some(trig) = HotZoneTrigger::from_key(tk) else {
                    continue;
                };
                if let Some(cfg) = parse_hotcorner_action_json(tv) {
                    prof.set(zone, trig, cfg);
                }
            }
        }

        // 3. 清除单个热区 `clearZone`
        if let Some(cz) = obj.get("clearZone").and_then(Value::as_object)
            && let Some(zone) = cz.get("zone").and_then(Value::as_str).and_then(HotZone::from_key)
        {
            let target_mon = cz
                .get("monitorId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty() && !s.eq_ignore_ascii_case("shared"));
            let prof = if let Some(mid) = target_mon {
                self.monitors.get_mut(mid).map(|ov| &mut ov.profile)
            } else {
                Some(&mut self.shared)
            };
            if let Some(p) = prof {
                for t in ALL_HOT_ZONE_TRIGGERS {
                    p.set(zone, t, HotCornerConfig::default());
                }
            }
        }

        // 4. 多显示器作用域切换 `monitorOverride`（支持 `copyFromShared`）
        if let Some(mo) = obj.get("monitorOverride").and_then(Value::as_object)
            && let Some(mid) = mo
                .get("monitorId")
                .and_then(Value::as_str)
                .map(str::trim)
                .filter(|s| !s.is_empty())
        {
            let mode = MonitorScopeMode::parse(
                mo.get("mode").and_then(Value::as_str).unwrap_or("inherit"),
            );
            let copy_from_shared = mo
                .get("copyFromShared")
                .and_then(Value::as_bool)
                .unwrap_or(false);
            match mode {
                MonitorScopeMode::Inherit => {
                    self.monitors.remove(mid);
                }
                MonitorScopeMode::Disabled => {
                    let ov = self.monitors.entry(mid.to_string()).or_default();
                    ov.mode = MonitorScopeMode::Disabled;
                }
                MonitorScopeMode::Custom => {
                    let shared_clone = self.shared.clone();
                    let ov = self.monitors.entry(mid.to_string()).or_default();
                    ov.mode = MonitorScopeMode::Custom;
                    if copy_from_shared || !ov.profile.has_any_action() {
                        ov.profile = shared_clone;
                    }
                }
            }
        }

        // 5. 部分 `shared` / `monitors` / 旧 4 角键合并（仅覆盖显式传入的键）
        if let Some(shared_obj) = obj.get("shared").and_then(Value::as_object) {
            merge_profile_json(&mut self.shared, shared_obj);
        }
        if let Some(mon_obj) = obj.get("monitors").and_then(Value::as_object) {
            for (mon_id, mon_val) in mon_obj {
                if mon_val.is_null() {
                    self.monitors.remove(mon_id);
                    continue;
                }
                let Some(m_obj) = mon_val.as_object() else {
                    continue;
                };
                let mode = m_obj
                    .get("mode")
                    .and_then(Value::as_str)
                    .map(MonitorScopeMode::parse);
                if mode == Some(MonitorScopeMode::Inherit) && m_obj.get("zones").is_none() {
                    self.monitors.remove(mon_id);
                    continue;
                }
                let entry = self.monitors.entry(mon_id.clone()).or_default();
                if let Some(m) = mode {
                    entry.mode = m;
                }
                if let Some(z_obj) = m_obj.get("zones").and_then(Value::as_object) {
                    merge_profile_json(&mut entry.profile, z_obj);
                }
            }
        }
        for (key, zone) in [
            ("topLeft", HotZone::TopLeft),
            ("topRight", HotZone::TopRight),
            ("bottomLeft", HotZone::BottomLeft),
            ("bottomRight", HotZone::BottomRight),
        ] {
            if let Some(val) = obj.get(key)
                && let Some(mut cfg) = parse_hotcorner_action_json(val)
            {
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
    merge_profile_json(&mut prof, obj);
    prof
}

fn merge_profile_json(prof: &mut HotZoneProfile, obj: &serde_json::Map<String, Value>) {
    for (zk, zv) in obj {
        let Some(zone) = HotZone::from_key(zk) else {
            continue;
        };
        if zv.is_null() {
            for t in ALL_HOT_ZONE_TRIGGERS {
                prof.set(zone, t, HotCornerConfig::default());
            }
            continue;
        }
        let Some(z_obj) = zv.as_object() else {
            continue;
        };
        for (tk, tv) in z_obj {
            let Some(trig) = HotZoneTrigger::from_key(tk) else {
                continue;
            };
            if tv.is_null() {
                prof.set(zone, trig, HotCornerConfig::default());
            } else if let Some(cfg) = parse_hotcorner_action_json(tv) {
                prof.set(zone, trig, cfg);
            }
        }
    }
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
            "commandIndex": cmd.to_cpp_index(),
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
                action: cmd.to_cpp_index().to_string(),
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
        let cmd = BuiltinCommand::from_cpp_index(idx).or_else(|| BuiltinCommand::from_index(idx))?;
        return Some(HotCornerConfig {
            action: cmd.to_cpp_index().to_string(),
            command_param: String::new(),
        });
    }
    if let Some(obj) = value.as_object() {
        let action_type = obj.get("actionType").and_then(Value::as_str).unwrap_or("");
        match action_type {
            "none" => return Some(HotCornerConfig::default()),
            "hotkey" => {
                let raw_ks = obj
                    .get("keyStroke")
                    .or_else(|| obj.get("hotkey"))
                    .and_then(Value::as_str)
                    .unwrap_or("");
                let ks = KeyStroke::parse_str(raw_ks);
                return Some(HotCornerConfig {
                    action: format!("{HOTCORNER_HOTKEY_PREFIX}{}", ks.to_display_string()),
                    command_param: obj
                        .get("commandParam")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                });
            }
            "run" => {
                let prog = obj
                    .get("programPath")
                    .or_else(|| obj.get("program"))
                    .or_else(|| obj.get("path"))
                    .or_else(|| obj.get("action"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim();
                let clean = prog.strip_prefix(HOTCORNER_RUN_PREFIX).unwrap_or(prog).trim();
                if clean.is_empty() {
                    return Some(HotCornerConfig::default());
                }
                return Some(HotCornerConfig {
                    action: format!("{HOTCORNER_RUN_PREFIX}{clean}"),
                    command_param: obj
                        .get("commandParam")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                });
            }
            "shell" => {
                let cmd = obj
                    .get("shellCommand")
                    .or_else(|| obj.get("command"))
                    .or_else(|| obj.get("action"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim();
                let clean = cmd.strip_prefix(HOTCORNER_SHELL_PREFIX).unwrap_or(cmd).trim();
                if clean.is_empty() {
                    return Some(HotCornerConfig::default());
                }
                return Some(HotCornerConfig {
                    action: format!("{HOTCORNER_SHELL_PREFIX}{clean}"),
                    command_param: obj
                        .get("commandParam")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                });
            }
            "lua" => {
                let script = obj
                    .get("luaScript")
                    .or_else(|| obj.get("script"))
                    .or_else(|| obj.get("action"))
                    .and_then(Value::as_str)
                    .unwrap_or_default()
                    .trim();
                let clean = script.strip_prefix(HOTCORNER_LUA_PREFIX).unwrap_or(script).trim();
                if clean.is_empty() {
                    return Some(HotCornerConfig::default());
                }
                return Some(HotCornerConfig {
                    action: format!("{HOTCORNER_LUA_PREFIX}{clean}"),
                    command_param: obj
                        .get("commandParam")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                });
            }
            "builtin" => {
                let idx = obj.get("commandIndex").and_then(Value::as_i64)? as i32;
                if idx == -1 {
                    return Some(HotCornerConfig::default());
                }
                let cmd = BuiltinCommand::from_cpp_index(idx)
                    .or_else(|| BuiltinCommand::from_index(idx))?;
                return Some(HotCornerConfig {
                    action: cmd.to_cpp_index().to_string(),
                    command_param: obj
                        .get("commandParam")
                        .and_then(Value::as_str)
                        .unwrap_or_default()
                        .trim()
                        .to_string(),
                });
            }
            _ => {
                if let Some(p) = obj.get("programPath").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                    return Some(HotCornerConfig {
                        action: format!("{HOTCORNER_RUN_PREFIX}{p}"),
                        command_param: obj.get("commandParam").and_then(Value::as_str).unwrap_or_default().trim().to_string(),
                    });
                }
                if let Some(c) = obj.get("shellCommand").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                    return Some(HotCornerConfig {
                        action: format!("{HOTCORNER_SHELL_PREFIX}{c}"),
                        command_param: obj.get("commandParam").and_then(Value::as_str).unwrap_or_default().trim().to_string(),
                    });
                }
                if let Some(l) = obj.get("luaScript").and_then(Value::as_str).map(str::trim).filter(|s| !s.is_empty()) {
                    return Some(HotCornerConfig {
                        action: format!("{HOTCORNER_LUA_PREFIX}{l}"),
                        command_param: obj.get("commandParam").and_then(Value::as_str).unwrap_or_default().trim().to_string(),
                    });
                }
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

#[cfg(test)]
mod tests {
    use super::*;

    fn dual_monitors() -> Vec<MonitorRectInfo> {
        vec![
            MonitorRectInfo {
                id: "LEFT".to_string(),
                device_name: r"\\.\DISPLAY2".to_string(),
                display_name: "Left".to_string(),
                index: 2,
                is_primary: false,
                rc_monitor: ScreenRect::new(-1920, 0, 0, 1080),
                dpi_scale: 1.0,
            },
            MonitorRectInfo {
                id: "PRIMARY".to_string(),
                device_name: r"\\.\DISPLAY1".to_string(),
                display_name: "Primary".to_string(),
                index: 1,
                is_primary: true,
                rc_monitor: ScreenRect::new(0, 0, 1920, 1080),
                dpi_scale: 1.0,
            },
        ]
    }

    #[test]
    fn empty_hot_zone_never_illuminates_indicator_or_triggers() {
        let monitors = dual_monitors();
        let params = HotZoneGeometryParams::default();
        let mut st = HotCornerState {
            enabled: true,
            trigger_delay_ms: 200,
            show_zone_indicator: true,
            ..HotCornerState::default()
        };
        // 仅在 TopRight 绑定动作，TopLeft 保持空热区
        st.shared.set(
            HotZone::TopRight,
            HotZoneTrigger::Hover,
            HotCornerConfig {
                action: "builtin:capture".to_string(),
                command_param: String::new(),
            },
        );

        // 移入未绑定的主屏右下角 (1919, 1079) -> 绝不激活、绝不显示指示条
        let o1 = st.on_pointer_tick_with_input(
            HotCornerTickInput {
                pt: TrackPoint::new(1919, 1079),
                now_ms: 1000,
                ..Default::default()
            },
            &monitors,
            &params,
        );
        assert_eq!(o1.active_zone, HotZone::None);
        assert!(!o1.should_show_indicator);
        assert!(o1.triggered.is_none());

        // 移入已绑定的主屏右上角 (1919, 0) -> 正常激活并亮微光指示条
        let o2 = st.on_pointer_tick_with_input(
            HotCornerTickInput {
                pt: TrackPoint::new(1919, 0),
                now_ms: 1100,
                ..Default::default()
            },
            &monitors,
            &params,
        );
        assert_eq!(o2.active_zone, HotZone::TopRight);
        assert!(o2.should_show_indicator);
    }

    #[test]
    fn hover_cooldown_1000ms_prevents_rapid_retrigger_after_reentry() {
        let monitors = dual_monitors();
        let params = HotZoneGeometryParams::default();
        let mut st = HotCornerState {
            enabled: true,
            trigger_delay_ms: 200,
            show_zone_indicator: true,
            ..HotCornerState::default()
        };
        st.shared.set(
            HotZone::TopRight,
            HotZoneTrigger::Hover,
            HotCornerConfig {
                action: "builtin:capture".to_string(),
                command_param: String::new(),
            },
        );

        // 第一次进入并悬停 200ms 触发
        assert!(st
            .on_pointer_tick(TrackPoint::new(1919, 0), 1000, &monitors, false, &params)
            .is_none());
        let hit1 = st.on_pointer_tick(TrackPoint::new(1919, 0), 1200, &monitors, false, &params);
        assert!(hit1.is_some());

        // 迅速离开再立即回到角落（处于 1000ms 冷却期内）：绝不连发
        assert!(st
            .on_pointer_tick(TrackPoint::new(900, 500), 1300, &monitors, false, &params)
            .is_none());
        assert!(st
            .on_pointer_tick(TrackPoint::new(1919, 0), 1400, &monitors, false, &params)
            .is_none());
        assert!(st
            .on_pointer_tick(TrackPoint::new(1919, 0), 1800, &monitors, false, &params)
            .is_none());

        // 越过 1200 + 1000 = 2200ms 冷却期后才允许再次触发
        let hit2 = st.on_pointer_tick(TrackPoint::new(1919, 0), 2250, &monitors, false, &params);
        assert!(hit2.is_some());
    }

    #[test]
    fn dragging_with_mouse_buttons_down_resets_hover_dwell_timer() {
        let monitors = dual_monitors();
        let params = HotZoneGeometryParams::default();
        let mut st = HotCornerState {
            enabled: true,
            trigger_delay_ms: 250,
            show_zone_indicator: true,
            ..HotCornerState::default()
        };
        st.shared.set(
            HotZone::TopRight,
            HotZoneTrigger::Hover,
            HotCornerConfig {
                action: "builtin:search".to_string(),
                command_param: String::new(),
            },
        );

        // 拖文件到右上角持续按住鼠标键 600ms：计时被反复重置，绝不误触发
        for t in [1000u64, 1150, 1300, 1450, 1600] {
            let out = st.on_pointer_tick_with_input(
                HotCornerTickInput {
                    pt: TrackPoint::new(1919, 0),
                    now_ms: t,
                    pointer_buttons_down: true,
                    ..Default::default()
                },
                &monitors,
                &params,
            );
            assert!(out.triggered.is_none());
            assert_eq!(out.dwell_progress, 0.0);
        }

        // 松手后 100ms 仍未达 250ms 延迟，不触发但读条递增
        let mid = st.on_pointer_tick_with_input(
            HotCornerTickInput {
                pt: TrackPoint::new(1919, 0),
                now_ms: 1700,
                pointer_buttons_down: false,
                ..Default::default()
            },
            &monitors,
            &params,
        );
        assert!(mid.triggered.is_none());
        assert!(mid.dwell_progress > 0.3 && mid.dwell_progress < 0.6);

        // 松手满 250ms 后正常触发并产生脉冲
        let fired = st.on_pointer_tick_with_input(
            HotCornerTickInput {
                pt: TrackPoint::new(1919, 0),
                now_ms: 1860,
                pointer_buttons_down: false,
                ..Default::default()
            },
            &monitors,
            &params,
        );
        assert!(fired.triggered.is_some());
        assert!(fired.pulsed);
        assert_eq!(fired.dwell_progress, 1.0);
    }

    #[test]
    fn shared_monitor_boundary_requires_350ms_stillness_and_suppresses_pass_through_glow() {
        let monitors = dual_monitors();
        let params = HotZoneGeometryParams::default();
        let mut st = HotCornerState {
            enabled: true,
            trigger_delay_ms: 200,
            show_zone_indicator: true,
            ignore_shared_edges: false, // 允许共享边触发，但必须受 >= 350ms 静止确认保护
            ..HotCornerState::default()
        };
        st.shared.set(
            HotZone::RightEdge,
            HotZoneTrigger::Hover,
            HotCornerConfig {
                action: "builtin:search".to_string(),
                command_param: String::new(),
            },
        );

        // 1. 光标在左屏右边（与主屏共享的拼接边 x=-1）滑过：移动中绝不亮指示条也不触发
        let pass1 = st.on_pointer_tick_with_input(
            HotCornerTickInput {
                pt: TrackPoint::new(-1, 500),
                now_ms: 1000,
                ..Default::default()
            },
            &monitors,
            &params,
        );
        assert_eq!(pass1.active_zone, HotZone::None);
        assert!(!pass1.should_show_indicator);

        let pass2 = st.on_pointer_tick_with_input(
            HotCornerTickInput {
                pt: TrackPoint::new(-1, 510),
                now_ms: 1200,
                ..Default::default()
            },
            &monitors,
            &params,
        );
        assert_eq!(pass2.active_zone, HotZone::None);
        assert!(!pass2.should_show_indicator);

        // 2. 光标在 (-1, 510) 处静止 300ms (< 350ms 门控)：仍不亮指示条也不触发
        let wait_short = st.on_pointer_tick_with_input(
            HotCornerTickInput {
                pt: TrackPoint::new(-1, 510),
                now_ms: 1500,
                ..Default::default()
            },
            &monitors,
            &params,
        );
        assert_eq!(wait_short.active_zone, HotZone::None);
        assert!(!wait_short.should_show_indicator);
        assert!(wait_short.triggered.is_none());

        // 3. 静止满 350ms (1200 + 350 = 1550ms)：通过门控，点亮指示条并触发悬停动作
        let confirmed = st.on_pointer_tick_with_input(
            HotCornerTickInput {
                pt: TrackPoint::new(-1, 510),
                now_ms: 1560,
                ..Default::default()
            },
            &monitors,
            &params,
        );
        assert_eq!(confirmed.active_zone, HotZone::RightEdge);
        assert!(confirmed.should_show_indicator);
        assert!(confirmed.triggered.is_some());
        assert!(confirmed.pulsed);
    }
}
