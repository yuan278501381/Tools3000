//! R3.1 截图与录屏平级解耦取景模式 (`FrozenFrame | LivePassthrough`)、独立开关门禁与双开软联动状态机。

use crate::geometry::{ScreenPoint, ScreenRect, clamp_rect_to_bounds};

/// 共享取景采集模式（正交双模）。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SelectorCaptureMode {
    /// 冻结全屏帧模式：供截图 / 独立 OCR / 区域标注使用，支持选区放大镜与 UIA/边缘吸附。
    FrozenFrame,
    /// 活屏穿透模式：供录屏使用，不冻屏、穿透鼠标预览、只渲染外部边框与悬浮工具条。
    LivePassthrough,
}

impl SelectorCaptureMode {
    pub const fn allows_magnifier(self) -> bool {
        matches!(self, Self::FrozenFrame)
    }

    pub const fn freezes_screen(self) -> bool {
        matches!(self, Self::FrozenFrame)
    }

    pub const fn passthrough_interior_mouse(self) -> bool {
        matches!(self, Self::LivePassthrough)
    }
}

/// 发起取景的平级业务角色。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SelectorClientRole {
    Screenshot,
    Recording,
    Ocr,
    RegionAnnotator,
}

impl SelectorClientRole {
    /// 返回该角色默认绑定的取景采集模式。
    pub const fn default_capture_mode(self) -> SelectorCaptureMode {
        match self {
            Self::Screenshot | Self::Ocr | Self::RegionAnnotator => {
                SelectorCaptureMode::FrozenFrame
            }
            Self::Recording => SelectorCaptureMode::LivePassthrough,
        }
    }
}

/// 取景器生命周期阶段。
#[derive(Debug, Clone, Copy, PartialEq, Eq, Hash)]
pub enum SelectorPhase {
    Idle,
    Selecting,
    Adjusting,
    Confirmed,
    Cancelled,
}

/// R3.1 独立功能开关快照（与老版 `/plugins/capture/enabled` 自动迁移结果对齐）。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SelectorFeatureFlags {
    pub screenshot_enabled: bool,
    pub recording_enabled: bool,
    pub pin_enabled: bool,
    pub ocr_enabled: bool,
}

impl Default for SelectorFeatureFlags {
    fn default() -> Self {
        Self {
            screenshot_enabled: true,
            recording_enabled: true,
            pin_enabled: true,
            ocr_enabled: true,
        }
    }
}

impl SelectorFeatureFlags {
    /// 判断指定业务角色在当前独立开关下是否允许启动取景器。
    pub const fn is_role_enabled(self, role: SelectorClientRole) -> bool {
        match role {
            SelectorClientRole::Screenshot | SelectorClientRole::RegionAnnotator => {
                self.screenshot_enabled
            }
            SelectorClientRole::Recording => self.recording_enabled,
            SelectorClientRole::Ocr => self.ocr_enabled,
        }
    }

    /// 截图工具栏是否允许展示“一键切录屏”软联动按钮。
    #[inline]
    pub const fn can_soft_link_to_recording(self) -> bool {
        self.screenshot_enabled && self.recording_enabled
    }

    /// 录屏工具条是否允许展示“抓拍并贴图”软联动按钮。
    #[inline]
    pub const fn can_soft_link_recording_snapshot_pin(self) -> bool {
        self.recording_enabled && (self.pin_enabled || self.screenshot_enabled)
    }
}

/// 双开软联动切换动作结果。
#[derive(Debug, Clone, Copy, PartialEq, Eq)]
pub struct SoftLinkTransition {
    pub new_role: SelectorClientRole,
    pub new_mode: SelectorCaptureMode,
    pub preserved_rect: ScreenRect,
}

/// 取景器核心状态机。
#[derive(Debug, Clone, PartialEq, Eq)]
pub struct SelectorSessionState {
    pub role: SelectorClientRole,
    pub mode: SelectorCaptureMode,
    pub phase: SelectorPhase,
    pub virtual_bounds: ScreenRect,
    pub drag_anchor: Option<ScreenPoint>,
    pub selection: Option<ScreenRect>,
    pub features: SelectorFeatureFlags,
    pub soft_link_snapshot_count: u32,
}

impl SelectorSessionState {
    pub fn new_idle(virtual_bounds: ScreenRect, features: SelectorFeatureFlags) -> Self {
        Self {
            role: SelectorClientRole::Screenshot,
            mode: SelectorCaptureMode::FrozenFrame,
            phase: SelectorPhase::Idle,
            virtual_bounds,
            drag_anchor: None,
            selection: None,
            features,
            soft_link_snapshot_count: 0,
        }
    }

    /// 启动指定角色取景（严格检查 R3.1 独立功能开关）。
    pub fn begin_for_role(&mut self, role: SelectorClientRole) -> Result<(), &'static str> {
        if !self.features.is_role_enabled(role) {
            return Err("requested feature is disabled by R3.1 independent switch");
        }
        self.role = role;
        self.mode = role.default_capture_mode();
        self.phase = SelectorPhase::Selecting;
        self.drag_anchor = None;
        self.selection = None;
        Ok(())
    }

    /// 更新当前选区并自动夹紧至虚拟桌面边界。
    pub fn set_selection_clamped(&mut self, rect: ScreenRect, min_size: i32) -> Option<ScreenRect> {
        let clamped = clamp_rect_to_bounds(rect, self.virtual_bounds, min_size);
        self.selection = clamped;
        if clamped.is_some() && self.phase == SelectorPhase::Selecting {
            self.phase = SelectorPhase::Adjusting;
        }
        clamped
    }

    /// 确认当前选区。
    pub fn confirm_selection(&mut self) -> Result<ScreenRect, &'static str> {
        let Some(rect) = self.selection.filter(|r| !r.is_empty()) else {
            return Err("cannot confirm empty selection");
        };
        self.phase = SelectorPhase::Confirmed;
        Ok(rect)
    }

    /// 取消取景并重置瞬态选区。
    pub fn cancel(&mut self) {
        self.phase = SelectorPhase::Cancelled;
        self.drag_anchor = None;
        self.selection = None;
    }

    /// R3.1 软联动 1：截图 `FrozenFrame` 工具栏直接原地无缝切换至录屏 `LivePassthrough`，保留当前有效选区。
    pub fn soft_link_switch_to_recording(&mut self) -> Result<SoftLinkTransition, &'static str> {
        if !self.features.can_soft_link_to_recording() {
            return Err("recording soft-link disabled");
        }
        if self.mode != SelectorCaptureMode::FrozenFrame {
            return Err("soft-link to recording requires FrozenFrame source mode");
        }
        let Some(rect) = self.selection.filter(|r| !r.is_empty()) else {
            return Err("cannot switch to recording without a valid selection rectangle");
        };
        self.role = SelectorClientRole::Recording;
        self.mode = SelectorCaptureMode::LivePassthrough;
        self.phase = SelectorPhase::Adjusting;
        Ok(SoftLinkTransition {
            new_role: self.role,
            new_mode: self.mode,
            preserved_rect: rect,
        })
    }

    /// R3.1 软联动 2：录屏 `LivePassthrough` 期间抓拍当前录制框生成贴图（保持录屏态不断流）。
    pub fn soft_link_snapshot_pin_during_recording(&mut self) -> Result<ScreenRect, &'static str> {
        if !self.features.can_soft_link_recording_snapshot_pin() {
            return Err("recording snapshot-pin soft-link disabled");
        }
        if self.mode != SelectorCaptureMode::LivePassthrough {
            return Err("snapshot-pin soft-link requires active LivePassthrough recording");
        }
        let Some(rect) = self.selection.filter(|r| !r.is_empty()) else {
            return Err("no active recording region to snapshot");
        };
        self.soft_link_snapshot_count = self.soft_link_snapshot_count.saturating_add(1);
        Ok(rect)
    }
}
